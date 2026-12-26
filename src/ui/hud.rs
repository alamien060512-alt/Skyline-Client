//! HUD widgets, crosshair, hotbar, waypoint labels and mod overlays.

use super::theme;
use crate::assets::terrain::Terrain;
use crate::game::Game;
use crate::mods::fabric_loader::Draw;
use crate::mods::flarial_suite::{Module, Setting, Suite};
use crate::qol::inventory::{HOTBAR, ItemStack};
use crate::qol::keybinds::{Action, ChordState};
use crate::render::camera::Camera;
use crate::render::debug_overlay::{biome_name, direction};
use crate::render::entity::{LOCAL_SKIN, Look, Pose, Scene, Texture};
use crate::world::block::{Shape as BlockShape, registry};
use egui::{Align2, Color32, CornerRadius, Mesh, Pos2, Rect, Shape, Stroke, TextureHandle, Vec2, pos2, vec2};
use std::collections::HashMap;

/// Block textures as egui images, created on demand.
#[derive(Default)]
pub struct Icons {
    layers: HashMap<u16, TextureHandle>,
    pub skin: Option<TextureHandle>,
    pub cape: Option<TextureHandle>,
}

impl Icons {
    pub fn clear(&mut self) {
        self.layers.clear();
    }

    fn layer(&mut self, ctx: &egui::Context, t: &Terrain, l: u16, tint: [f32; 3]) -> egui::TextureId {
        self.layers
            .entry(l)
            .or_insert_with(|| {
                let i = &t.layers[usize::from(l).min(t.layers.len() - 1)];
                let mut px = i.as_raw().clone();
                // Solid textures use alpha as a tint mask; bake it for display.
                let cutout = i.pixels().filter(|p| p.0[3] == 0).count() * 8 > (i.width() * i.height()) as usize && tint == [1.0; 3];
                for p in px.chunks_exact_mut(4) {
                    let a = f32::from(p[3]) / 255.0;
                    (0..3).for_each(|k| p[k] = (f32::from(p[k]) * (1.0 + (tint[k] - 1.0) * a)) as u8);
                    if !cutout && tint != [1.0; 3] {
                        p[3] = 255;
                    }
                }
                ctx.load_texture(format!("block{l}"), egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], &px), egui::TextureOptions::NEAREST)
            })
            .id()
    }

    /// Paints an item: blocks as a small isometric cube, plants flat, other items as a tile.
    pub fn item(&mut self, p: &egui::Painter, t: &Terrain, rect: Rect, name: &str) {
        let found = {
            let reg = registry();
            let states = reg.default_states(name);
            reg.find(name, &states).map(|id| (id, *reg.props(id)))
        };
        let Some((id, props)) = found.filter(|(id, _)| (id.0 as usize) < t.faces.len()) else {
            let h = name.bytes().fold(5u32, |h, b| h.wrapping_mul(31) ^ u32::from(b));
            let c = Color32::from_rgb(90 + (h % 130) as u8, 90 + (h / 131 % 130) as u8, 90 + (h / 17_161 % 130) as u8);
            p.rect_filled(rect.shrink(rect.width() * 0.16), 3.0, c);
            let short: String = crate::world::block::display_name(name).chars().take(2).collect();
            p.text(rect.center(), Align2::CENTER_CENTER, short, theme::font(rect.width() * 0.36), Color32::BLACK);
            return;
        };
        let f = t.faces[id.0 as usize];
        let tint = crate::render::mesh::tint_rgb(1, props.tint);
        let quad = |c: [Pos2; 4], v0: f32, shade: u8, tex: egui::TextureId| {
            let mut m = Mesh::with_texture(tex);
            for (pos, uv) in c.into_iter().zip([pos2(0.0, v0), pos2(1.0, v0), pos2(1.0, 1.0), pos2(0.0, 1.0)]) {
                m.vertices.push(egui::epaint::Vertex { pos, uv, color: Color32::from_gray(shade) });
            }
            m.indices.extend([0, 1, 2, 0, 2, 3]);
            Shape::mesh(m)
        };
        if matches!(props.shape, BlockShape::Cross | BlockShape::Torch | BlockShape::Panel { .. } | BlockShape::Pane) {
            let r = rect.shrink(rect.width() * 0.1);
            let tex = self.layer(p.ctx(), t, f[4], tint);
            p.add(quad([r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()], 0.0, 255, tex));
            return;
        }
        let h = match props.shape {
            BlockShape::Slice { bottom, top } => f32::from(top - bottom).max(1.0) / 16.0,
            _ => 1.0,
        };
        let (c, s) = (rect.center(), rect.width() * 0.42);
        let up = vec2(0.0, s * 1.05 * h);
        let top = c + vec2(0.0, s * 0.5 * h) - up;
        let (north, front) = (top - vec2(0.0, s * 0.5), top + vec2(0.0, s * 0.5));
        let (east, west) = (top + vec2(s, 0.0), top - vec2(s, 0.0));
        let t3 = self.layer(p.ctx(), t, f[3], tint);
        let t5 = self.layer(p.ctx(), t, f[5], tint);
        let t1 = self.layer(p.ctx(), t, f[1], tint);
        p.add(quad([west, north, east, front], 0.0, 255, t3));
        p.add(quad([west, front, front + up, west + up], 1.0 - h, 205, t5));
        p.add(quad([front, east, east + up, front + up], 1.0 - h, 150, t1));
    }

    pub fn stack(&mut self, p: &egui::Painter, t: &Terrain, rect: Rect, s: &ItemStack) {
        self.item(p, t, rect.shrink(rect.width() * 0.1), &s.name);
        if s.count > 1 {
            let at = rect.right_bottom() - vec2(3.0, 1.0);
            let f = theme::font(rect.width() * 0.34);
            p.text(at + vec2(1.0, 1.0), Align2::RIGHT_BOTTOM, s.count, f.clone(), Color32::BLACK);
            p.text(at, Align2::RIGHT_BOTTOM, s.count, f, Color32::WHITE);
        }
        if let Some((used, max)) = s.damage.filter(|d| d.1 > 0) {
            let k = 1.0 - f32::from(used) / f32::from(max);
            let bar = Rect::from_min_size(rect.left_bottom() + vec2(4.0, -5.0), vec2((rect.width() - 8.0) * k, 2.0));
            p.rect_filled(bar, 0.0, theme::DANGER.lerp_to_gamma(theme::GOOD, k));
        }
    }

    /// Software-projected player model for the paperdoll and wardrobe.
    pub fn paperdoll(&self, p: &egui::Painter, rect: Rect, skin: &crate::world::Skin, pose: Pose, spin: f32) {
        let Some(tex) = &self.skin else { return };
        let mut scene = Scene::default();
        let look = Look { color: [255; 4], overlay: [0; 4], sky: 255, block: 0, unlit: true };
        crate::render::entity::player(&mut scene, LOCAL_SKIN, skin, glam::Vec3::ZERO, pose, look);
        let view = glam::Mat4::from_rotation_x(0.18) * glam::Mat4::from_rotation_y(spin.to_radians());
        let k = rect.height() / 2.25;
        let mut tris: Vec<(f32, egui::TextureId, [egui::epaint::Vertex; 3])> = Vec::new();
        for (key, verts) in &scene.solid {
            let id = match key {
                Texture::Cape(_) => match &self.cape {
                    Some(c) => c.id(),
                    None => continue,
                },
                _ => tex.id(),
            };
            for t in verts.chunks_exact(3) {
                let q = [0, 1, 2].map(|i| view.transform_point3(glam::Vec3::from(t[i].pos) - glam::Vec3::Y * 0.95));
                // The viewer looks from +Z; drop faces pointing away.
                if (q[1] - q[0]).truncate().perp_dot((q[2] - q[0]).truncate()) <= 0.0 {
                    continue;
                }
                let v = [0, 1, 2].map(|i| egui::epaint::Vertex {
                    pos: rect.center() + vec2(q[i].x, -q[i].y) * k,
                    uv: pos2(t[i].uv[0], t[i].uv[1]),
                    color: Color32::from_gray(t[i].light[2].saturating_add(30)),
                });
                tris.push(((q[0].z + q[1].z + q[2].z) / 3.0, id, v));
            }
        }
        tris.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, id, v) in tris {
            let mut m = Mesh::with_texture(id);
            m.vertices.extend(v);
            m.indices.extend([0, 1, 2]);
            p.add(Shape::mesh(m));
        }
    }
}

pub struct HudData<'a> {
    pub game: &'a mut Game,
    pub keys: &'a ChordState,
    pub terrain: &'a Terrain,
    pub icons: &'a mut Icons,
    pub minimap: Option<&'a TextureHandle>,
    pub fps: f32,
    pub time: f64,
    /// Shows sample values for empty widgets.
    pub editing: bool,
}

fn rgba(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

struct Style {
    color: Color32,
    background: Color32,
    radius: CornerRadius,
    shadow: bool,
    size: f32,
}

fn style(m: &Module, time: f64) -> Style {
    let s = m.f("scale").max(0.1);
    Style { color: rgba(m.color("color", time)), background: rgba(m.color("background", time)), radius: CornerRadius::same(m.f("radius") as u8), shadow: m.on("shadow"), size: 14.0 * s }
}

/// Anchor from the 0-1 position, kept on screen for the given size.
fn place(m: &Module, screen: Rect, size: Vec2) -> Rect {
    let min = screen.min + vec2(m.f("x"), m.f("y")) * screen.size();
    let max = screen.max - size - vec2(2.0, 2.0);
    Rect::from_min_size(pos2(min.x.min(max.x).max(screen.left()), min.y.min(max.y).max(screen.top())), size)
}

fn text(p: &egui::Painter, at: Pos2, a: Align2, t: &str, s: &Style) {
    if s.shadow {
        p.text(at + vec2(1.0, 1.0), a, t, theme::font(s.size), Color32::from_black_alpha(s.color.a() / 2));
    }
    p.text(at, a, t, theme::font(s.size), s.color);
}

fn lines(p: &egui::Painter, screen: Rect, m: &Module, time: f64, rows: &[String]) -> Rect {
    let s = style(m, time);
    let w = rows.iter().map(|r| p.layout_no_wrap(r.clone(), theme::font(s.size), s.color).size().x).fold(0.0, f32::max);
    let pad = vec2(6.0, 3.0) * m.f("scale");
    let row = s.size * 1.25;
    let r = place(m, screen, vec2(w, row * rows.len() as f32) + pad * 2.0);
    p.rect_filled(r, s.radius, s.background);
    for (i, t) in rows.iter().enumerate() {
        text(p, r.min + pad + vec2(0.0, i as f32 * row), Align2::LEFT_TOP, t, &s);
    }
    r
}

fn effect_name(id: i32) -> &'static str {
    const NAMES: [&str; 31] = [
        "?", "Speed", "Slowness", "Haste", "Mining Fatigue", "Strength", "Instant Health", "Instant Damage", "Jump Boost", "Nausea", "Regeneration", "Resistance", "Fire Resistance",
        "Water Breathing", "Invisibility", "Blindness", "Night Vision", "Hunger", "Weakness", "Poison", "Wither", "Health Boost", "Absorption", "Saturation", "Levitation", "Fatal Poison",
        "Conduit Power", "Slow Falling", "Bad Omen", "Village Hero", "Darkness",
    ];
    NAMES.get(id.max(0) as usize).copied().unwrap_or("Effect")
}

/// Paints one widget and returns its rectangle, or `None` when it has nothing to show.
pub fn widget(p: &egui::Painter, screen: Rect, m: &Module, d: &mut HudData<'_>) -> Option<Rect> {
    let t = d.time;
    let g = &mut *d.game;
    let fmt = |v: String| m.text("format").replace("{}", &v);
    let rows: Vec<String> = match m.id {
        "fps" => vec![fmt(format!("{:.0}", d.fps))],
        "cps" => {
            let (l, r) = (g.left.count(), g.right.count());
            let mut v = format!("{l} | {r} CPS");
            if m.on("peak") {
                v += &format!("  (peak {})", g.left.peak);
            }
            vec![v]
        }
        "combo" if g.combo > 0 || d.editing => vec![fmt(g.combo.to_string())],
        "reach" if g.reach > 0.0 || d.editing => vec![fmt(format!("{:.2}", g.reach))],
        "coords" => {
            let q = g.player.pos;
            let mut v = vec![format!("XYZ {:.0} {:.0} {:.0}", q.x.floor(), q.y.floor(), q.z.floor())];
            if m.on("nether") {
                let k = if g.world.dimension == 1 { 8.0 } else { 0.125 };
                v.push(format!("{} {:.0} {:.0}", if g.world.dimension == 1 { "Overworld" } else { "Nether" }, q.x * k, q.z * k));
            }
            if m.on("biome") {
                let b = q.floor().as_ivec3();
                v.push(g.world.chunks.get(&(b.x >> 4, b.z >> 4)).map_or("...", |c| biome_name(c.biomes[((b.z & 15) * 16 + (b.x & 15)) as usize])).into());
            }
            if m.on("direction") {
                let (f, a) = direction(g.player.yaw);
                v.push(format!("Facing {f} ({a})"));
            }
            v
        }
        "ping" => {
            let mut v = vec![g.ping.map_or("Local world".to_string(), |p| format!("{p} ms"))];
            if m.on("address") {
                v.push(g.name.clone());
            }
            v
        }
        "speed" => vec![fmt(format!("{:.2}", (g.player.pos - g.player.prev_pos).with_y(0.0).length() * 20.0))],
        "clock" => {
            let mut v = vec![format!("{} UTC", crate::util::clock())];
            if let Some(mem) = crate::util::memory_mib().filter(|_| m.on("memory")) {
                v.push(format!("{mem} MiB"));
            }
            v
        }
        "potions" => g
            .world
            .effects
            .iter()
            .map(|e| {
                let s = e.ticks / 20;
                format!("{} {}  {}:{:02}", effect_name(e.id), e.amplifier + 1, s / 60, s % 60)
            })
            .chain((d.editing && g.world.effects.is_empty()).then(|| "Speed 2  1:30".to_string()))
            .collect(),
        "materials" => {
            let n = m.f("rows") as usize;
            let mut v: Vec<String> = g.materials.iter().filter(|x| x.missing > 0).take(n).map(|x| format!("{}  {}/{}", x.label, x.total - x.missing, x.total)).collect();
            if v.is_empty() && d.editing {
                v.push("Stone  12/64".into());
            }
            v
        }
        "recording" => match &g.recorder {
            Some(r) => vec![format!("• REC {}:{:02}", r.tick / 1200, r.tick / 20 % 60)],
            None if d.editing => vec!["• REC 0:00".into()],
            None => vec![],
        },
        "keystrokes" => return Some(keystrokes(p, screen, m, d)),
        "armor" => return armor(p, screen, m, d),
        "scoreboard" => return scoreboard(p, screen, m, d),
        "tablist" => return tablist(p, screen, m, d),
        "minimap" => return minimap(p, screen, m, d),
        "paperdoll" => {
            let k = m.f("scale");
            let r = place(m, screen, vec2(60.0, 110.0) * k);
            let s = style(m, t);
            p.rect_filled(r, s.radius, s.background);
            let q = &g.player;
            let pose = Pose { walk: t as f32 * 6.0, speed: ((q.pos - q.prev_pos).length() * 5.0).min(1.0) as f32, sneak: q.sneaking, pitch: q.pitch, ..Pose::default() };
            d.icons.paperdoll(p, r.shrink(4.0), &g.local_skin, pose, 20.0);
            return Some(r);
        }
        _ => vec![],
    };
    (!rows.is_empty()).then(|| lines(p, screen, m, t, &rows))
}

fn keystrokes(p: &egui::Painter, screen: Rect, m: &Module, d: &mut HudData<'_>) -> Rect {
    let s = style(m, d.time);
    let k = 30.0 * m.f("scale");
    let gap = 3.0;
    let (mouse, space) = (m.on("mouse"), m.on("space"));
    let h = 2.0 + f32::from(u8::from(mouse)) * 0.8 + f32::from(u8::from(space)) * 0.5;
    let r = place(m, screen, vec2(3.0 * k + 2.0 * gap, h * (k + gap)));
    let pressed = rgba(m.color("pressed", d.time));
    let key = |x: f32, y: f32, w: f32, hh: f32, label: &str, a: Action| {
        let on = d.keys.is_down(a);
        let q = Rect::from_min_size(r.min + vec2(x * (k + gap), y * (k + gap)), vec2(w * k + (w - 1.0) * gap, hh * k));
        p.rect_filled(q, s.radius, if on { pressed } else { s.background });
        let c = if on { Color32::BLACK } else { s.color };
        p.text(q.center(), Align2::CENTER_CENTER, label, theme::font(s.size * if hh < 1.0 { 0.75 } else { 1.0 }), c);
    };
    key(1.0, 0.0, 1.0, 1.0, "W", Action::Forward);
    key(0.0, 1.0, 1.0, 1.0, "A", Action::Left);
    key(1.0, 1.0, 1.0, 1.0, "S", Action::Back);
    key(2.0, 1.0, 1.0, 1.0, "D", Action::Right);
    let mut y = 2.0;
    if mouse {
        let (l, rr) = (d.game.left.count(), d.game.right.count());
        key(0.0, y, 1.5, 0.75, &if l > 0 { format!("{l} CPS") } else { "LMB".into() }, Action::Attack);
        key(1.5, y, 1.5, 0.75, &if rr > 0 { format!("{rr} CPS") } else { "RMB".into() }, Action::Use);
        y += 0.8;
    }
    if space {
        key(0.0, y, 3.0, 0.45, "—", Action::Jump);
    }
    r
}

fn armor(p: &egui::Painter, screen: Rect, m: &Module, d: &mut HudData<'_>) -> Option<Rect> {
    let mut items: Vec<ItemStack> = d.game.inventory.armor.iter().flatten().cloned().collect();
    items.extend(d.game.inventory.held().filter(|h| h.damage.is_some()).cloned());
    if items.is_empty() {
        if !d.editing {
            return None;
        }
        items = ["helmet", "chestplate", "leggings", "boots"].iter().map(|n| ItemStack { name: format!("minecraft:diamond_{n}"), count: 1, damage: Some((90, 363)) }).collect();
    }
    let s = style(m, d.time);
    let k = 26.0 * m.f("scale");
    let vertical = m.on("vertical");
    let cell = if vertical { vec2(k * 2.6, k) } else { vec2(k, k * 1.6) };
    let n = items.len() as f32;
    let r = place(m, screen, if vertical { vec2(cell.x, cell.y * n) } else { vec2(cell.x * n, cell.y) });
    p.rect_filled(r, s.radius, s.background);
    for (i, it) in items.iter().enumerate() {
        let o = r.min + if vertical { vec2(0.0, i as f32 * cell.y) } else { vec2(i as f32 * cell.x, 0.0) };
        d.icons.stack(p, d.terrain, Rect::from_min_size(o, Vec2::splat(k)), it);
        if let Some((used, max)) = it.damage.filter(|_| m.on("percent")) {
            let t = format!("{}%", 100 - u32::from(used) * 100 / u32::from(max.max(1)));
            let (at, a) = if vertical { (o + vec2(k * 1.1, k / 2.0), Align2::LEFT_CENTER) } else { (o + vec2(k / 2.0, k * 1.1), Align2::CENTER_TOP) };
            p.text(at, a, t, theme::font(s.size * 0.8), s.color);
        }
    }
    Some(r)
}

fn scoreboard(p: &egui::Painter, screen: Rect, m: &Module, d: &HudData<'_>) -> Option<Rect> {
    let b = &d.game.world.scoreboard;
    let mut rows: Vec<(String, i32)> = b.entries.iter().take(15).map(|e| (e.name.clone(), e.score)).collect();
    let mut title = b.title.clone();
    if rows.is_empty() || b.objective.is_empty() {
        if !d.editing {
            return None;
        }
        title = "§6Scoreboard".into();
        rows = vec![("§aKills".into(), 3), ("Deaths".into(), 1)];
    }
    let s = style(m, d.time);
    let job = |t: &str| p.layout_job(theme::formatted(t, theme::font(s.size), s.color, f32::INFINITY));
    let head = job(&title);
    let galleys: Vec<_> = rows.iter().map(|r| (job(&r.0), r.1)).collect();
    let nums = m.on("numbers");
    let w = galleys.iter().map(|g| g.0.size().x + if nums { s.size * 2.0 } else { 0.0 }).fold(head.size().x, f32::max) + 14.0;
    let row = s.size * 1.3;
    let r = place(m, screen, vec2(w, row * (rows.len() + 1) as f32 + 6.0));
    p.rect_filled(r, s.radius, s.background);
    p.galley(pos2(r.center().x - head.size().x / 2.0, r.top() + 3.0), head, s.color);
    for (i, (g, n)) in galleys.into_iter().enumerate() {
        let y = r.top() + 3.0 + row * (i + 1) as f32;
        p.galley(pos2(r.left() + 7.0, y), g, s.color);
        if nums {
            p.text(pos2(r.right() - 7.0, y), Align2::RIGHT_TOP, n, theme::font(s.size), theme::DANGER);
        }
    }
    Some(r)
}

fn tablist(p: &egui::Painter, screen: Rect, m: &Module, d: &HudData<'_>) -> Option<Rect> {
    if !d.keys.is_down(Action::PlayerList) && !d.editing {
        return None;
    }
    let mut names: Vec<&String> = d.game.world.players.values().collect();
    names.sort_by_key(|n| n.to_lowercase());
    let s = style(m, d.time);
    let per = 20;
    let cols = names.len().div_ceil(per).clamp(1, 4);
    let (cw, row) = (150.0 * m.f("scale"), s.size * 1.35);
    let shown = names.len().min(per).max(1) as f32;
    let head = if m.on("count") { row } else { 0.0 };
    let r = place(m, screen, vec2(cw * cols as f32 + 10.0, row * shown + 10.0 + head));
    p.rect_filled(r, s.radius, s.background);
    if head > 0.0 {
        p.text(pos2(r.center().x, r.top() + 4.0), Align2::CENTER_TOP, format!("{} players online", names.len()), theme::font(s.size), theme::DIM);
    }
    for (i, n) in names.iter().take(per * cols).enumerate() {
        let at = r.min + vec2(6.0 + (i / per) as f32 * cw, 5.0 + head + (i % per) as f32 * row);
        p.galley(at, p.layout_job(theme::formatted(n, theme::font(s.size), s.color, f32::INFINITY)), s.color);
    }
    Some(r)
}

fn minimap(p: &egui::Painter, screen: Rect, m: &Module, d: &HudData<'_>) -> Option<Rect> {
    let tex = d.minimap?;
    let s = style(m, d.time);
    let size = 130.0 * m.f("scale");
    let r = place(m, screen, vec2(size, size));
    p.rect_filled(r.expand(3.0), s.radius, s.background);
    let mut mesh = egui::epaint::RectShape::filled(r, s.radius, Color32::WHITE);
    mesh.brush = Some(std::sync::Arc::new(egui::epaint::Brush { fill_texture_id: tex.id(), uv: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)) }));
    p.add(mesh);
    let g = &d.game;
    let zoom = f64::from(m.f("zoom"));
    let clip = p.with_clip_rect(r);
    for w in g.waypoints.iter().filter(|w| w.dimension == g.world.dimension) {
        let o = (w.pos - g.player.pos) / zoom;
        let o = vec2(o.x as f32, o.z as f32).clamp(Vec2::splat(-0.47), Vec2::splat(0.47)) * size;
        clip.circle(r.center() + o, 3.5, rgba(w.color), Stroke::new(1.0, Color32::BLACK));
    }
    let a = g.player.yaw.to_radians();
    let f = vec2(-a.sin(), a.cos());
    let c = r.center();
    clip.add(Shape::convex_polygon(vec![c + f * 7.0, c + f.rot90() * 4.0 - f * 4.0, c - f.rot90() * 4.0 - f * 4.0], Color32::WHITE, Stroke::new(1.0, Color32::BLACK)));
    p.text(pos2(r.center().x, r.top() + 1.0), Align2::CENTER_TOP, "N", theme::font(11.0), s.color);
    Some(r)
}

/// Draws the whole HUD.
pub fn show(ctx: &egui::Context, suite: &Suite, d: &mut HudData<'_>, cam: &Camera, mod_draws: &[Draw]) {
    let screen = ctx.content_rect();
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("hud")));
    if !d.game.is_replay() {
        crosshair(&p, screen, suite, d);
        hotbar(&p, screen, d);
    }
    for m in suite.modules.iter().filter(|m| m.hud && m.enabled) {
        // The replay viewer has its own controls; only passive widgets stay.
        if !d.game.is_replay() || m.id == "fps" {
            widget(&p, screen, m, d);
        }
    }
    if suite.active("waypoints").is_some() {
        waypoint_labels(&p, screen, d.game, cam);
    }
    if let Some((t, at)) = &d.game.title {
        let age = at.elapsed().as_secs_f32();
        if age < 3.5 {
            let a = ((3.5 - age).min(1.0) * 255.0) as u8;
            let g = p.layout_job(theme::formatted(t, theme::font(26.0), Color32::from_white_alpha(a), screen.width() * 0.8));
            p.galley(pos2(screen.center().x - g.size().x / 2.0, screen.top() + screen.height() * 0.28), g, Color32::WHITE);
        }
    }
    if suite.active("toggle_sprint").is_some_and(|m| m.on("indicator")) && d.game.player.sprinting {
        p.text(screen.left_bottom() + vec2(8.0, -44.0), Align2::LEFT_BOTTOM, "Sprinting", theme::font(12.0), theme::DIM);
    }
    let k = |c: u32| {
        let [r, g, b, a] = c.to_be_bytes();
        Color32::from_rgba_unmultiplied(r, g, b, a)
    };
    for draw in mod_draws {
        match draw {
            Draw::Text { x, y, color, text } => {
                p.text(screen.min + vec2(*x, *y), Align2::LEFT_TOP, text, theme::font(14.0), k(*color));
            }
            Draw::Rect { x, y, w, h, color } => {
                p.rect_filled(Rect::from_min_size(screen.min + vec2(*x, *y), vec2(*w, *h)), 0.0, k(*color));
            }
            Draw::Box { .. } => {}
        }
    }
}

fn crosshair(p: &egui::Painter, screen: Rect, suite: &Suite, d: &HudData<'_>) {
    let c = screen.center();
    let on_entity = d.game.target_entity.is_some();
    if let Some(m) = suite.active("crosshair")
        && let Some(Setting::Pixels(px)) = m.setting("pixels")
    {
        let col = rgba(m.color(if on_entity { "highlight" } else { "color" }, d.time));
        let k = 1.5 * m.f("scale");
        for (y, row) in px.iter().enumerate() {
            for x in 0..15 {
                if row >> x & 1 == 1 {
                    p.rect_filled(Rect::from_min_size(c + vec2(x as f32 - 7.5, y as f32 - 7.5) * k, Vec2::splat(k)), 0.0, col);
                }
            }
        }
        return;
    }
    let col = Color32::from_white_alpha(210);
    p.rect_filled(Rect::from_center_size(c, vec2(16.0, 2.0)), 0.0, col);
    p.rect_filled(Rect::from_center_size(c, vec2(2.0, 16.0)), 0.0, col);
}

const K: f32 = 42.0;

pub fn hotbar_rect(screen: Rect) -> Rect {
    Rect::from_center_size(pos2(screen.center().x, screen.bottom() - K / 2.0 - 6.0), vec2(K * HOTBAR as f32, K))
}

fn hotbar(p: &egui::Painter, screen: Rect, d: &mut HudData<'_>) {
    let r = hotbar_rect(screen);
    p.rect(r.expand(2.0), 8.0, theme::glass(170), Stroke::new(1.0, Color32::from_white_alpha(28)), egui::StrokeKind::Outside);
    let sel = d.game.inventory.selected;
    for i in 0..HOTBAR {
        let q = Rect::from_min_size(r.min + vec2(i as f32 * K, 0.0), Vec2::splat(K));
        if i == sel {
            p.rect(q.shrink(1.0), 7.0, Color32::from_white_alpha(26), Stroke::new(2.0, theme::ACCENT), egui::StrokeKind::Inside);
        }
        if let Some(s) = &d.game.inventory.slots[i] {
            d.icons.stack(p, d.terrain, q.shrink(3.0), s);
        }
    }
    if let Some(s) = &d.game.inventory.offhand {
        let q = Rect::from_min_size(r.min - vec2(K + 10.0, 0.0), Vec2::splat(K));
        p.rect_filled(q, 8.0, theme::glass(170));
        d.icons.stack(p, d.terrain, q.shrink(3.0), s);
    }
    if let Some(s) = d.game.inventory.held() {
        p.text(pos2(r.center().x, r.top() - if d.game.creative { 6.0 } else { 24.0 }), Align2::CENTER_BOTTOM, crate::world::block::display_name(&s.name), theme::font(13.0), theme::TEXT);
    }
    if !d.game.creative {
        for i in 0..10 {
            let v = d.game.player.health - i as f32 * 2.0;
            let c = if v >= 2.0 { theme::DANGER } else if v >= 1.0 { Color32::from_rgb(150, 60, 60) } else { Color32::from_black_alpha(140) };
            let at = r.min + vec2(9.0 + i as f32 * 17.0, -12.0);
            for o in [-3.2, 3.2] {
                p.circle_filled(at + vec2(o, -1.0), 3.8, c);
            }
            p.add(Shape::convex_polygon(vec![at + vec2(-6.4, 0.6), at + vec2(6.4, 0.6), at + vec2(0.0, 7.0)], c, Stroke::NONE));
        }
    }
    if let Some(b) = d.game.break_progress() {
        let w = 60.0;
        let q = Rect::from_min_size(screen.center() + vec2(-w / 2.0, 22.0), vec2(w, 4.0));
        p.rect_filled(q, 2.0, Color32::from_black_alpha(140));
        p.rect_filled(Rect::from_min_size(q.min, vec2(w * b.min(1.0), 4.0)), 2.0, theme::ACCENT);
    }
}

fn waypoint_labels(p: &egui::Painter, screen: Rect, g: &Game, cam: &Camera) {
    let vp = cam.projection(screen.width() / screen.height()) * cam.view();
    for w in g.waypoints.iter().filter(|w| w.dimension == g.world.dimension) {
        let rel = w.pos + glam::DVec3::Y * 1.5 - cam.pos;
        let q = vp * rel.as_vec3().extend(1.0);
        if q.w <= 0.1 {
            continue;
        }
        let at = pos2(screen.center().x + q.x / q.w * screen.width() / 2.0, screen.center().y - q.y / q.w * screen.height() / 2.0);
        if screen.contains(at) {
            let t = format!("{}  {:.0} m", w.name, rel.length());
            let r = p.layout_no_wrap(t.clone(), theme::font(12.0), Color32::WHITE).size();
            p.rect_filled(Rect::from_center_size(at, r + vec2(10.0, 4.0)), 4.0, Color32::from_black_alpha(130));
            p.text(at, Align2::CENTER_CENTER, t, theme::font(12.0), rgba(w.color));
        }
    }
}

/// F3 overlay.
pub fn debug(ctx: &egui::Context, info: &crate::render::debug_overlay::DebugInfo<'_>, help: bool, icon: &TextureHandle) {
    let screen = ctx.content_rect();
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("f3")));
    let (mut left, right) = crate::render::debug_overlay::lines(info);
    if help {
        left.push(String::new());
        left.extend(crate::render::debug_overlay::HELP.iter().map(|s| s.to_string()));
    }
    p.image(icon.id(), Rect::from_min_size(screen.min + vec2(4.0, 4.0), Vec2::splat(30.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    for (rows, x, a) in [(left, screen.left() + 4.0, Align2::LEFT_TOP), (right, screen.right() - 4.0, Align2::RIGHT_TOP)] {
        let mut y = screen.top() + if a == Align2::LEFT_TOP { 38.0 } else { 4.0 };
        for l in rows {
            if !l.is_empty() {
                let g = p.layout_no_wrap(l, theme::mono(12.5), theme::TEXT);
                let r = a.anchor_size(pos2(x, y), g.size());
                p.rect_filled(r.expand2(vec2(3.0, 0.5)), 0.0, Color32::from_black_alpha(110));
                p.galley(r.min, g, theme::TEXT);
            }
            y += 16.0;
        }
    }
}

/// Top-down map image around the player.
pub fn minimap_image(g: &Game, colors: &[[u8; 3]], span: i32) -> egui::ColorImage {
    let reg = registry();
    let c = g.player.pos.floor().as_ivec3();
    let n = span as usize;
    let mut px = vec![Color32::from_gray(18); n * n];
    let height = |x: i32, z: i32| g.world.surface(x, z);
    for z in 0..span {
        for x in 0..span {
            let (wx, wz) = (c.x + x - span / 2, c.z + z - span / 2);
            let Some(h) = height(wx, wz) else { continue };
            let id = g.world.block(glam::IVec3::new(wx, h - 1, wz));
            let ch = &g.world.chunks[&(wx >> 4, wz >> 4)];
            let t = crate::render::mesh::tint_rgb(ch.biomes[((wz & 15) * 16 + (wx & 15)) as usize], reg.props(id).tint);
            let base = colors.get(id.0 as usize).copied().unwrap_or([120; 3]);
            // Slope shading like in-game maps.
            let k = match height(wx, wz - 1).map(|n| h.cmp(&n)) {
                Some(std::cmp::Ordering::Greater) => 1.0,
                Some(std::cmp::Ordering::Less) => 0.7,
                _ => 0.86,
            };
            let v = |i: usize| (f32::from(base[i]) * t[i] * k) as u8;
            px[(z * span + x) as usize] = Color32::from_rgb(v(0), v(1), v(2));
        }
    }
    egui::ColorImage::new([n, n], px)
}
