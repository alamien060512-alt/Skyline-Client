//! Replay viewer controls: timeline, camera modes, keyframes and video export.

use super::{UiAction, theme};
use crate::game::Game;
use crate::replay::exporter::{FRAME_RATES, RESOLUTIONS, VideoSettings};
use crate::replay::viewer::{CameraMode, Keyframe, SPEEDS, Viewer};
use egui::{Align2, Color32, Rect, RichText, Sense, Stroke, pos2, vec2};

#[derive(Default)]
pub struct ReplayUi {
    pub hidden: bool,
    pub export: bool,
    pub settings: VideoSettings,
    /// Set when the user drags the playhead.
    pub seek: Option<f64>,
}

fn clock(ticks: f64) -> String {
    let s = ticks / 20.0;
    format!("{}:{:05.2}", (s / 60.0) as u32, s % 60.0)
}

pub fn show(ctx: &egui::Context, st: &mut ReplayUi, v: &mut Viewer, g: &Game, fov: f32, progress: Option<f32>, out: &mut Vec<UiAction>) {
    if let Some(p) = progress {
        egui::Window::new("Rendering video").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.add(egui::ProgressBar::new(p).show_percentage());
            theme::dim(ui, "Every frame is rendered exactly, however long it takes.");
            if ui.button("Cancel").clicked() {
                out.push(UiAction::CancelRender);
            }
        });
        return;
    }
    if st.hidden {
        return;
    }
    let screen = ctx.content_rect();
    egui::Window::new("timeline").title_bar(false).resizable(false).anchor(Align2::CENTER_BOTTOM, [0.0, -10.0]).frame(theme::card().fill(theme::glass(215))).show(ctx, |ui| {
        ui.set_width((screen.width() - 80.0).min(980.0));
        ui.horizontal(|ui| {
            if ui.button(RichText::new(if v.playing { "Pause" } else { "Play" }).strong()).clicked() {
                if !v.playing && v.time >= v.duration() {
                    st.seek = Some(0.0);
                }
                v.playing ^= true;
            }
            ui.label(RichText::new(format!("{} / {}", clock(v.time), clock(v.duration()))).monospace());
            ui.add(egui::Slider::new(&mut v.speed, SPEEDS).logarithmic(true).suffix("x").text("Speed"));
            ui.separator();
            for (m, l) in [(CameraMode::Free, "Free cam"), (CameraMode::Recorded, "First person"), (CameraMode::Path, "Camera path")] {
                let ok = m != CameraMode::Path || v.camera.keys.len() > 1;
                if ui.add_enabled(ok, egui::Button::selectable(v.mode == m, l)).clicked() {
                    v.mode = m;
                }
            }
            egui::ComboBox::from_id_salt("spectate").selected_text(if let CameraMode::Spectate(_) = v.mode { "Spectating" } else { "Spectate..." }).show_ui(ui, |ui| {
                let mut list: Vec<_> = g.world.entities.values().filter(|e| e.state.kind != "minecraft:item").collect();
                list.sort_by_key(|e| (e.state.name.is_empty(), e.state.name.clone(), e.state.id));
                for e in list.into_iter().take(100) {
                    let n = if e.state.name.is_empty() { crate::world::block::display_name(&e.state.kind) } else { e.state.name.clone() };
                    if ui.selectable_label(v.mode == CameraMode::Spectate(e.state.id), format!("{n} #{}", e.state.id % 10_000)).clicked() {
                        v.mode = CameraMode::Spectate(e.state.id);
                    }
                }
            });
        });
        timeline(ui, st, v);
        ui.horizontal(|ui| {
            if ui.button("Add keyframe (K)").clicked() || ctx.input(|i| i.key_pressed(egui::Key::K)) {
                let p = v.pose(&g.world).unwrap_or(crate::replay::viewer::Pose { pos: g.player.pos, yaw: g.player.yaw, pitch: g.player.pitch, fov });
                v.camera.insert(Keyframe { tick: v.time, pos: p.pos, yaw: p.yaw, pitch: p.pitch, fov: p.fov });
                save(v);
            }
            let near = v.camera.keys.iter().position(|k| (k.tick - v.time).abs() < 6.0);
            if ui.add_enabled(near.is_some(), egui::Button::new("Remove keyframe")).clicked()
                && let Some(i) = near
            {
                v.camera.keys.remove(i);
                save(v);
            }
            if let Some(k) = near.and_then(|i| v.camera.keys.get_mut(i))
                && ui.add(egui::Slider::new(&mut k.fov, 10.0..=120.0).text("Keyframe FOV")).drag_stopped()
            {
                save(v);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::danger(ui, "Close").clicked() {
                    out.push(UiAction::LeaveGame);
                }
                if theme::primary(ui, "Export video").clicked() {
                    st.export ^= true;
                }
                theme::dim(ui, "F1 hides this");
            });
        });
        if st.export {
            ui.separator();
            ui.horizontal(|ui| {
                for (n, w, h) in RESOLUTIONS {
                    if ui.selectable_label(st.settings.width == w, n).clicked() {
                        (st.settings.width, st.settings.height) = (w, h);
                    }
                }
                ui.separator();
                for f in FRAME_RATES {
                    ui.selectable_value(&mut st.settings.fps, f, format!("{f} fps"));
                }
                ui.separator();
                let mut blur = st.settings.blur > 1;
                if ui.checkbox(&mut blur, "Motion blur").changed() {
                    st.settings.blur = if blur { 8 } else { 1 };
                }
                if theme::primary(ui, "Render").clicked() {
                    out.push(UiAction::RenderVideo(st.settings));
                    st.export = false;
                }
            });
            let span = if v.mode == CameraMode::Path { "the camera path" } else { "the whole replay" };
            let how = if crate::replay::exporter::ffmpeg().is_some() { "an .mp4 file" } else { "numbered PNG frames, because FFmpeg was not found" };
            theme::dim(ui, format!("Renders {span} at {:.1}x speed to videos/ as {how}.", v.speed));
        }
    });
}

fn save(v: &Viewer) {
    if let Err(e) = v.save_camera() {
        log::warn!("camera path: {e:#}");
    }
}

fn timeline(ui: &mut egui::Ui, st: &mut ReplayUi, v: &Viewer) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click_and_drag());
    let p = ui.painter();
    let bar = Rect::from_min_max(pos2(rect.left(), rect.center().y - 4.0), pos2(rect.right(), rect.center().y + 4.0));
    p.rect_filled(bar, 4.0, Color32::from_white_alpha(28));
    let d = v.duration().max(1.0);
    let x = |t: f64| rect.left() + (t / d) as f32 * rect.width();
    p.rect_filled(Rect::from_min_max(bar.min, pos2(x(v.time), bar.max.y)), 4.0, theme::ACCENT);
    for k in &v.camera.keys {
        let c = pos2(x(k.tick), rect.center().y);
        p.add(egui::Shape::convex_polygon(vec![c - vec2(0.0, 8.0), c + vec2(6.0, 0.0), c + vec2(0.0, 8.0), c - vec2(6.0, 0.0)], theme::CYAN, Stroke::new(1.0, Color32::BLACK)));
    }
    p.circle_filled(pos2(x(v.time), rect.center().y), 7.0, Color32::WHITE);
    if let Some(at) = r.interact_pointer_pos() {
        st.seek = Some(f64::from(((at.x - rect.left()) / rect.width()).clamp(0.0, 1.0)) * d);
    }
}
