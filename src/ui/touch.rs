//! On-screen controls for Android.

use crate::game::Touch;
use crate::qol::keybinds::Action;
use egui::{Align2, Color32, Id, Pos2, Rect, Sense, Vec2, pos2};

#[derive(Default)]
pub struct TouchState {
    pub touch: Touch,
    /// Camera drag since the last frame, in points.
    pub look: Vec2,
    pub press: Vec<Action>,
    pub release: Vec<Action>,
    pub open_mods: bool,
    pub open_menu: bool,
    pub open_chat: bool,
    pub open_inventory: bool,
    held: Option<f64>,
}

fn button(ui: &mut egui::Ui, at: Pos2, r: f32, label: &str, id: &str) -> egui::Response {
    let resp = ui.interact(Rect::from_center_size(at, Vec2::splat(r * 2.0)), Id::unique(id), Sense::click_and_drag());
    let on = resp.is_pointer_button_down_on();
    ui.painter().circle(at, r, Color32::from_white_alpha(if on { 90 } else { 36 }), (1.5, Color32::from_white_alpha(120)));
    ui.painter().text(at, Align2::CENTER_CENTER, label, super::theme::font(r * 0.62), Color32::WHITE);
    resp
}

impl TouchState {
    /// Draws the overlay across the whole screen below other UI.
    pub fn show(&mut self, ctx: &egui::Context) {
        *self = Self { touch: self.touch, held: self.held, ..Default::default() };
        let s = ctx.content_rect();
        egui::Area::new(egui::Id::unique("touch")).order(egui::Order::Background).fixed_pos(s.min).show(ctx, |ui| {
            // Anywhere without a control turns the camera; a tap uses, a long press attacks.
            let look = ui.interact(s, Id::unique("look"), Sense::click_and_drag());
            self.look = look.drag_delta() * 2.2;
            let now = ui.input(|i| i.time);
            if look.is_pointer_button_down_on() {
                let start = *self.held.get_or_insert(now);
                let still = ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()).is_some_and(|(a, b)| a.distance(b) < 18.0));
                if now - start > 0.28 && still && start > 0.0 {
                    self.press.push(Action::Attack);
                    self.held = Some(-1.0);
                }
                ctx.request_repaint();
            } else if let Some(start) = self.held.take() {
                if start < 0.0 {
                    self.release.push(Action::Attack);
                } else if look.clicked() {
                    self.press.extend([Action::Attack, Action::Use]);
                    self.release.extend([Action::Attack, Action::Use]);
                }
            }
            let base = pos2(s.left() + 110.0, s.bottom() - 120.0);
            let pad = ui.interact(Rect::from_center_size(base, Vec2::splat(190.0)), Id::unique("stick"), Sense::drag());
            ui.painter().circle(base, 78.0, Color32::from_white_alpha(20), (1.5, Color32::from_white_alpha(90)));
            let d = pad.interact_pointer_pos().map_or(Vec2::ZERO, |p| (p - base) / 78.0);
            let v = if d.length() > 1.0 { d.normalized() } else { d };
            ui.painter().circle_filled(base + v * 60.0, 30.0, Color32::from_white_alpha(110));
            self.touch.stick = glam::Vec2::new(v.x, -v.y);
            // Pushing past the rim sprints.
            self.touch.sprint = d.y < -1.25;
            self.touch.jump = button(ui, pos2(s.right() - 80.0, s.bottom() - 130.0), 38.0, "Jump", "jump").is_pointer_button_down_on();
            if button(ui, pos2(s.right() - 170.0, s.bottom() - 80.0), 30.0, "Sneak", "sneak").clicked() {
                self.touch.sneak ^= true;
            }
            self.open_mods = button(ui, pos2(s.right() - 40.0, s.top() + 100.0), 24.0, "Mod", "mods").clicked();
            self.open_menu = button(ui, pos2(s.center().x - 34.0, s.top() + 26.0), 20.0, "II", "pause").clicked();
            self.open_chat = button(ui, pos2(s.center().x + 14.0, s.top() + 26.0), 20.0, "...", "talk").clicked();
            self.open_inventory = button(ui, pos2(s.center().x + 250.0, s.bottom() - 30.0), 22.0, "Inv", "bag").clicked();
        });
    }
}
