//! Java-style chat: fading lines, history, tab completion and clickable text.

use super::{UiAction, theme};
use crate::game::Game;
use crate::qol::chat::{Span, spans};
use egui::{Align2, Color32, Key, RichText};

const FADE: f32 = 10.0;

pub fn show(ctx: &egui::Context, g: &mut Game, out: &mut Vec<UiAction>) {
    let screen = ctx.content_rect();
    let width = (screen.width() * 0.42).clamp(260.0, 620.0);
    let height = if g.chat.open { screen.height() * 0.5 } else { screen.height() * 0.28 };
    egui::Area::new(egui::Id::unique("chat")).anchor(Align2::LEFT_BOTTOM, [8.0, -64.0]).interactable(g.chat.open).show(ctx, |ui| {
        ui.set_width(width);
        if g.chat.open {
            theme::card().inner_margin(8.0).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(height).stick_to_bottom(true).auto_shrink([false, true]).show(ui, |ui| {
                    ui.set_width(width - 16.0);
                    let from = g.chat.lines.len().saturating_sub(200);
                    for l in &g.chat.lines[from..] {
                        line(ui, &l.display(), out);
                    }
                });
                input(ui, g, width, out);
            });
        } else {
            let recent: Vec<_> = g.chat.lines.iter().rev().take_while(|l| l.at.elapsed().as_secs_f32() < FADE).take(10).collect();
            ui.spacing_mut().item_spacing.y = 1.0;
            for l in recent.into_iter().rev() {
                let a = ((FADE - l.at.elapsed().as_secs_f32()).clamp(0.0, 1.0) * 255.0) as u8;
                let job = theme::formatted(&l.display(), theme::font(14.0), Color32::from_white_alpha(a), width);
                egui::Frame::new().fill(Color32::from_black_alpha(a / 3)).inner_margin(egui::Margin::symmetric(5, 1)).show(ui, |ui| ui.label(job));
            }
            if !g.chat.lines.is_empty() {
                ctx.request_repaint_after_secs(0.1);
            }
        }
    });
}

fn line(ui: &mut egui::Ui, text: &str, out: &mut Vec<UiAction>) {
    let parts = spans(text);
    if let [Span::Text(t)] = parts.as_slice() {
        ui.label(theme::formatted(t, theme::font(14.0), theme::TEXT, ui.available_width()));
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for p in parts {
            match p {
                Span::Text(t) => {
                    ui.label(theme::formatted(&t, theme::font(14.0), theme::TEXT, f32::INFINITY));
                }
                Span::Link(l) => {
                    if ui.link(&l).on_hover_text("Open in your browser").clicked() {
                        out.push(UiAction::OpenUrl(l));
                    }
                }
                Span::Coords([x, y, z]) => {
                    let t = format!("{x} {y} {z}");
                    if ui.link(RichText::new(&t).color(theme::ACCENT)).on_hover_text("Copy coordinates").clicked() {
                        out.push(UiAction::Copy(t));
                    }
                }
            }
        }
    });
}

fn input(ui: &mut egui::Ui, g: &mut Game, width: f32, out: &mut Vec<UiAction>) {
    if !g.chat.suggestions.is_empty() {
        theme::dim(ui, g.chat.suggestions.iter().take(8).cloned().collect::<Vec<_>>().join("   "));
    }
    // Taken before the text field sees them; Tab would otherwise move the focus.
    let (tab, up, down, enter) = ui.input_mut(|i| {
        let none = egui::Modifiers::NONE;
        (i.consume_key(none, Key::Tab), i.consume_key(none, Key::ArrowUp), i.consume_key(none, Key::ArrowDown), i.consume_key(none, Key::Enter))
    });
    let id = egui::Id::unique("chat input");
    let mut moved = false;
    if tab {
        let players: Vec<String> = g.world.players.values().cloned().collect();
        let commands = g.commands.clone();
        g.chat.complete(&commands, &players);
        moved = true;
    }
    if up || down {
        g.chat.browse(up);
        moved = true;
    }
    let edit = egui::TextEdit::singleline(&mut g.chat.input).id(id).desired_width(width - 32.0).char_limit(512).hint_text("Message or /command").lock_focus(true).show(ui);
    if edit.response.changed() {
        g.chat.edited();
    }
    if moved {
        let mut s = edit.state;
        let end = egui::text::CCursor::new(g.chat.input.chars().count());
        s.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        s.store(ui.ctx(), id);
    }
    if !edit.response.has_focus() {
        edit.response.request_focus();
    }
    if enter && let Some(t) = g.chat.submit() {
        out.push(UiAction::Say(t));
    }
}
