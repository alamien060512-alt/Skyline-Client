//! In-game panels: pause menu, inventory, schematics, death screen.

use super::hud::Icons;
use super::{UiAction, theme};
use crate::assets::terrain::Terrain;
use crate::game::Game;
use crate::qol::inventory::{HOTBAR, ItemStack, MAX_STACK, SIZE};
use crate::schematics::placement::LayerMode;
use crate::world::block::{display_name, registry};
use egui::{Align2, Color32, Key, PointerButton, RichText, Sense, Stroke, StrokeKind, Ui, vec2};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Pause,
    Inventory,
    Schematics,
}

#[derive(Default)]
pub struct InGame {
    pub panel: Option<Panel>,
    pub search: String,
    pub selection_name: String,
}

pub fn pause(ctx: &egui::Context, g: &Game, out: &mut Vec<UiAction>, open_settings: &mut Option<super::main_menu::Tab>) {
    egui::Window::new("pause").title_bar(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).frame(theme::card().fill(theme::glass(215))).show(ctx, |ui| {
        ui.set_width(280.0);
        ui.vertical_centered_justified(|ui| {
            theme::heading(ui, "Game menu");
            theme::dim(ui, &g.name);
            if theme::primary(ui, "Resume").clicked() {
                out.push(UiAction::Resume);
            }
            for (label, tab) in [("Resource packs", super::main_menu::Tab::Packs), ("Shaders", super::main_menu::Tab::Shaders), ("Wardrobe", super::main_menu::Tab::Wardrobe), ("Settings", super::main_menu::Tab::Settings), ("Controls", super::main_menu::Tab::Controls)] {
                if ui.button(label).clicked() {
                    *open_settings = Some(tab);
                }
            }
            if ui.button(if g.recorder.is_some() { "Stop recording" } else { "Record replay" }).clicked() {
                out.push(UiAction::ToggleRecording);
            }
            ui.add_space(6.0);
            theme::dim(ui, format!("Profile: {}", g.profile.label()));
            if theme::danger(ui, if g.is_single() { "Save and quit to title" } else { "Disconnect" }).clicked() {
                out.push(UiAction::LeaveGame);
            }
        });
    });
}

pub fn death(ctx: &egui::Context, out: &mut Vec<UiAction>) {
    ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("red"))).rect_filled(ctx.content_rect(), 0.0, Color32::from_rgba_unmultiplied(120, 0, 0, 90));
    egui::Window::new("death").title_bar(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).frame(theme::card()).show(ctx, |ui| {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("You died!").size(30.0).strong());
            if theme::primary(ui, "Respawn").clicked() {
                out.push(UiAction::Respawn);
            }
            if ui.button("Leave").clicked() {
                out.push(UiAction::LeaveGame);
            }
        });
    });
}

const CELL: f32 = 44.0;

fn slot(ui: &mut Ui, icons: &mut Icons, t: &Terrain, s: Option<&ItemStack>, selected: bool, advanced: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(CELL, CELL), Sense::click());
    let edge = if selected { theme::ACCENT } else { Color32::from_white_alpha(if r.hovered() { 90 } else { 24 }) };
    ui.painter().rect(rect, 7.0, Color32::from_white_alpha(if r.hovered() { 28 } else { 12 }), Stroke::new(1.0, edge), StrokeKind::Inside);
    let Some(s) = s else { return r };
    icons.stack(ui.painter(), t, rect.shrink(3.0), s);
    r.on_hover_ui(|ui| {
        ui.label(display_name(&s.name));
        if advanced {
            theme::dim(ui, &s.name);
            if let Some((u, m)) = s.damage {
                theme::dim(ui, format!("Durability: {} / {m}", m.saturating_sub(u)));
            }
        }
    })
}

/// Inventory with Java shortcuts. Contents are only editable in the player's own worlds, because
/// servers own the inventory there.
pub fn inventory(ctx: &egui::Context, g: &mut Game, st: &mut InGame, icons: &mut Icons, t: &Terrain) {
    let editable = g.is_single();
    let creative = g.creative && editable;
    let advanced = g.advanced_tooltips;
    egui::Window::new("inventory").title_bar(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).frame(theme::card().fill(theme::glass(225))).show(ctx, |ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        let mut hovered = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                theme::heading(ui, "Inventory");
                let order = (HOTBAR..SIZE).chain(0..HOTBAR);
                let mut act = None;
                egui::Grid::new("slots").spacing([4.0, 4.0]).show(ui, |ui| {
                    for (n, i) in order.enumerate() {
                        let r = slot(ui, icons, t, g.inventory.slots[i].as_ref(), i == g.inventory.selected, advanced);
                        if r.hovered() {
                            hovered = Some(i);
                        }
                        if r.clicked_by(PointerButton::Primary) {
                            act = Some((i, false));
                        } else if r.clicked_by(PointerButton::Secondary) {
                            act = Some((i, true));
                        }
                        if n % 9 == 8 {
                            ui.end_row();
                        }
                    }
                });
                if let Some((i, right)) = act.filter(|_| editable) {
                    if ui.input(|i| i.modifiers.shift) { g.inventory.quick_move(i) } else { g.inventory.click(i, right) }
                }
                ui.horizontal(|ui| {
                    theme::dim(ui, "Offhand");
                    let r = slot(ui, icons, t, g.inventory.offhand.as_ref(), false, advanced);
                    if r.clicked() && editable {
                        std::mem::swap(&mut g.inventory.offhand, &mut g.inventory.cursor);
                    }
                });
                theme::dim(ui, if editable { "Shift-click moves · 1-9 swaps · F offhand · Q drops" } else { "The server controls this inventory." });
            });
            if creative {
                ui.separator();
                ui.vertical(|ui| {
                    theme::heading(ui, "Blocks");
                    ui.add(egui::TextEdit::singleline(&mut st.search).hint_text("Search").desired_width(9.0 * CELL));
                    let q = st.search.to_lowercase();
                    let names: Vec<String> = {
                        let reg = registry();
                        let all: Vec<String> = if reg.has_vanilla() { reg.vanilla_names().cloned().collect() } else { STARTER.iter().map(|s| format!("minecraft:{s}")).collect() };
                        all.into_iter().filter(|n| n != "minecraft:air" && (n.contains(&q) || display_name(n).to_lowercase().contains(&q))).collect()
                    };
                    let rows = names.len().div_ceil(9);
                    egui::ScrollArea::vertical().max_height(6.0 * CELL).auto_shrink([false; 2]).show_rows(ui, CELL, rows, |ui, range| {
                        let shown: Vec<ItemStack> = names[range.start * 9..(range.end * 9).min(names.len())].iter().map(|n| ItemStack::new(n, 1)).collect();
                        crate::game::intern_items(shown.iter());
                        for row in shown.chunks(9) {
                            ui.horizontal(|ui| {
                                for s in row {
                                    let r = slot(ui, icons, t, Some(s), false, advanced);
                                    if r.clicked() {
                                        if ui.input(|i| i.modifiers.shift) {
                                            g.inventory.add(&s.name, MAX_STACK);
                                        } else {
                                            g.inventory.cursor = Some(ItemStack::new(&s.name, MAX_STACK));
                                        }
                                    }
                                }
                            });
                        }
                    });
                    if ui.button("Clear cursor").clicked() {
                        g.inventory.cursor = None;
                    }
                });
            }
        });
        if let Some(i) = hovered.filter(|_| editable && !ui.ctx().egui_wants_keyboard_input()) {
            const DIGITS: [Key; 9] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
            ui.input(|inp| {
                for (n, k) in DIGITS.iter().enumerate() {
                    if inp.key_pressed(*k) {
                        g.inventory.swap_hotbar(i, n);
                    }
                }
                if inp.key_pressed(Key::F) {
                    g.inventory.swap_offhand(i);
                }
                if inp.key_pressed(Key::Q) {
                    if inp.modifiers.ctrl {
                        g.inventory.slots[i] = None;
                    } else if let Some(s) = &mut g.inventory.slots[i] {
                        s.count -= 1;
                        if s.count == 0 {
                            g.inventory.slots[i] = None;
                        }
                    }
                }
            });
        }
    });
    if let (Some(c), Some(at)) = (g.inventory.cursor.clone(), ctx.pointer_latest_pos()) {
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("cursor item")));
        icons.stack(&p, t, egui::Rect::from_center_size(at, vec2(CELL, CELL)), &c);
    }
}

const STARTER: &[&str] = &[
    "stone", "cobblestone", "dirt", "grass_block", "sand", "sandstone", "gravel", "oak_planks", "oak_log", "oak_leaves", "oak_slab", "oak_stairs", "oak_fence", "glass", "torch", "glowstone",
    "brick_block", "stone_bricks", "white_wool", "red_wool", "blue_wool", "iron_block", "gold_block", "diamond_block", "obsidian", "bedrock", "snow", "ice", "water", "cactus",
];

pub fn schematics(ctx: &egui::Context, g: &mut Game, st: &mut InGame, files: &[PathBuf], out: &mut Vec<UiAction>) {
    egui::Window::new("Litematica").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_width(460.0);
        egui::CollapsingHeader::new("Load").default_open(g.placement.is_none()).show(ui, |ui| {
            if files.is_empty() {
                theme::dim(ui, "Put .litematic or .schem files into schematics/, or drop them onto the window.");
            }
            egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                for f in files {
                    if ui.button(f.file_name().unwrap_or_default().to_string_lossy()).clicked() {
                        out.push(UiAction::LoadSchematic(f.clone()));
                    }
                }
            });
        });
        let mut remove = false;
        if let Some(p) = &mut g.placement {
            ui.separator();
            ui.label(RichText::new(&p.schematic.name).strong());
            let s = p.schematic.size;
            theme::dim(ui, format!("{} x {} x {} · by {}", s.x, s.y, s.z, if p.schematic.author.is_empty() { "unknown" } else { &p.schematic.author }));
            ui.horizontal(|ui| {
                ui.label("Origin");
                for (v, l) in [(&mut p.origin.x, "X "), (&mut p.origin.y, "Y "), (&mut p.origin.z, "Z ")] {
                    ui.add(egui::DragValue::new(v).prefix(l));
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Rotate").clicked() {
                    p.rotation = (p.rotation + 1) % 4;
                }
                ui.checkbox(&mut p.mirror, "Mirror");
                ui.checkbox(&mut p.visible, "Visible");
                remove = theme::danger(ui, "Remove").clicked();
            });
            ui.horizontal(|ui| {
                ui.label("Layers");
                for (m, l) in [(LayerMode::All, "All"), (LayerMode::Single, "One"), (LayerMode::Below, "Up to"), (LayerMode::Above, "From")] {
                    ui.selectable_value(&mut p.mode, m, l);
                }
                if p.mode != LayerMode::All {
                    ui.add(egui::Slider::new(&mut p.layer, 0..=s.y - 1));
                }
            });
            ui.horizontal(|ui| {
                for (c, l) in [(Color32::from_rgb(64, 166, 255), "missing"), (theme::DANGER, "wrong block"), (Color32::from_rgb(255, 150, 30), "wrong state"), (Color32::from_rgb(255, 60, 255), "extra")] {
                    ui.colored_label(c, format!("■ {l}"));
                }
            });
            ui.label(RichText::new("Materials").strong());
            egui::ScrollArea::vertical().id_salt("materials").max_height(150.0).show(ui, |ui| {
                egui::Grid::new("materials").num_columns(3).striped(true).show(ui, |ui| {
                    for m in &g.materials {
                        ui.label(&m.label);
                        ui.label(format!("{} / {}", m.total - m.missing, m.total));
                        ui.colored_label(if m.missing == 0 { theme::GOOD } else { theme::WARN }, if m.missing == 0 { "done".into() } else { format!("{} missing", m.missing) });
                        ui.end_row();
                    }
                });
            });
        }
        if remove {
            g.placement = None;
        }
        ui.separator();
        ui.label(RichText::new("Save an area").strong());
        theme::dim(ui, "Look at a corner block and type /pos1, then /pos2 at the opposite corner.");
        let fmt = |p: Option<glam::IVec3>| p.map_or("not set".to_string(), |p| format!("{} {} {}", p.x, p.y, p.z));
        ui.label(format!("Corners: {}  to  {}", fmt(g.selection.0), fmt(g.selection.1)));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut st.selection_name).hint_text("Name").desired_width(160.0));
            let ready = g.selection.0.is_some() && g.selection.1.is_some() && !st.selection_name.trim().is_empty();
            for (l, sponge) in [("Export .litematic", false), ("Export .schem", true)] {
                if ui.add_enabled(ready, egui::Button::new(l)).clicked() {
                    out.push(UiAction::SaveSelection { name: st.selection_name.trim().into(), sponge });
                }
            }
        });
    });
}
