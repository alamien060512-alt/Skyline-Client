//! Colours, spacing and a few shared widgets.

use egui::{Color32, CornerRadius, FontId, Frame, Margin, Response, RichText, Stroke, Ui};

pub const TEXT: Color32 = Color32::from_rgb(236, 239, 245);
pub const DIM: Color32 = Color32::from_rgb(150, 160, 178);
/// The two sides of the emblem.
pub const ACCENT: Color32 = Color32::from_rgb(255, 146, 38);
pub const CYAN: Color32 = Color32::from_rgb(38, 206, 255);
pub const WARN: Color32 = Color32::from_rgb(255, 196, 92);
pub const DANGER: Color32 = Color32::from_rgb(240, 84, 84);
pub const GOOD: Color32 = Color32::from_rgb(96, 214, 128);

pub fn glass(alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(18, 22, 32, alpha)
}

pub fn install(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        v.override_text_color = Some(TEXT);
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = glass(238);
        v.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(22));
        v.window_corner_radius = CornerRadius::same(14);
        v.extreme_bg_color = Color32::from_rgba_unmultiplied(0, 0, 0, 120);
        v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.hyperlink_color = CYAN;
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::same(8);
        }
        v.widgets.inactive.weak_bg_fill = Color32::from_white_alpha(16);
        v.widgets.inactive.bg_fill = Color32::from_white_alpha(26);
        v.widgets.hovered.weak_bg_fill = Color32::from_white_alpha(32);
        v.widgets.active.weak_bg_fill = ACCENT.gamma_multiply(0.5);
        s.spacing.item_spacing = egui::vec2(8.0, 7.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.interact_size.y = if cfg!(target_os = "android") { 36.0 } else { 26.0 };
    });
}

pub fn card() -> Frame {
    Frame::new()
        .fill(glass(190))
        .stroke(Stroke::new(1.0, Color32::from_white_alpha(18)))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(14))
}

pub fn primary(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(text).strong().color(Color32::BLACK)).fill(ACCENT).min_size(egui::vec2(160.0, 34.0)))
}

pub fn danger(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(text).color(DANGER)))
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(19.0).strong());
}

pub fn dim(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text).color(DIM))
}

/// Pill switch.
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let (rect, mut r) = ui.allocate_exact_size(egui::vec2(38.0, 20.0), egui::Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *on, ""));
    let t = ui.ctx().animate_bool(r.id, *on);
    let off = Color32::from_white_alpha(38);
    ui.painter().rect_filled(rect, 10.0, off.lerp_to_gamma(ACCENT, t));
    let x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, t);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 7.5, Color32::WHITE);
    r
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}
pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Minecraft `§` colour codes as a laid-out job.
pub fn formatted(text: &str, font: FontId, base: Color32, wrap: f32) -> egui::text::LayoutJob {
    const COLORS: [u32; 16] = [
        0x00_0000, 0x00_00aa, 0x00_aa00, 0x00_aaaa, 0xaa_0000, 0xaa_00aa, 0xff_aa00, 0xaa_aaaa, 0x55_5555, 0x55_55ff, 0x55_ff55, 0x55_ffff, 0xff_5555, 0xff_55ff, 0xff_ff55, 0xff_ffff,
    ];
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap;
    let mut f = egui::TextFormat { font_id: font, color: base, ..Default::default() };
    let mut run = String::new();
    let mut it = text.chars();
    while let Some(c) = it.next() {
        if c != '§' {
            run.push(c);
            continue;
        }
        let Some(code) = it.next() else { break };
        if !run.is_empty() {
            job.append(&std::mem::take(&mut run), 0.0, f.clone());
        }
        match code.to_ascii_lowercase() {
            'r' => {
                f.color = base;
                f.italics = false;
            }
            'o' => f.italics = true,
            'g' => f.color = Color32::from_rgb(221, 214, 5),
            c => {
                if let Some(d) = c.to_digit(16) {
                    let [_, r, g, b] = COLORS[d as usize].to_be_bytes();
                    f.color = Color32::from_rgba_unmultiplied(r, g, b, base.a());
                }
            }
        }
    }
    job.append(&run, 0.0, f);
    job
}

/// Favorite marker, drawn as a shape because the bundled fonts lack the glyph.
pub fn star(p: &egui::Painter, center: egui::Pos2, r: f32, filled: bool) {
    let points: Vec<_> = (0..10)
        .map(|i| {
            let a = i as f32 * std::f32::consts::PI / 5.0 - std::f32::consts::FRAC_PI_2;
            center + egui::Vec2::angled(a) * if i % 2 == 0 { r } else { r * 0.45 }
        })
        .collect();
    if filled {
        // The outline is concave, so it is filled as a fan of kites.
        for i in (0..10).step_by(2) {
            p.add(egui::Shape::convex_polygon(vec![center, points[(i + 9) % 10], points[i], points[i + 1]], ACCENT, egui::Stroke::NONE));
        }
    } else {
        p.add(egui::Shape::closed_line(points, egui::Stroke::new(1.2, DIM)));
    }
}

/// Darkens the backdrop so text on it stays readable.
pub fn scrim(ui: &egui::Ui) {
    ui.painter().rect_filled(ui.ctx().content_rect(), 0.0, Color32::from_rgba_unmultiplied(6, 8, 16, 130));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every symbol used in interface strings must exist in the bundled fonts.
    #[test]
    fn glyphs_exist() {
        let ctx = egui::Context::default();
        install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        let sources = [include_str!("hud.rs"), include_str!("main_menu.rs"), include_str!("ingame.rs"), include_str!("mod_menu.rs"), include_str!("settings.rs"), include_str!("replay.rs")];
        let missing: String = sources.iter().flat_map(|s| s.chars()).filter(|c| !c.is_ascii() && !ctx.fonts_mut(|f| f.has_glyph(&font(14.0), *c))).collect();
        assert_eq!(missing, "");
    }
}
