//! The HUD layer: one document drawn once, then only the values that changed.
//!
//! The caller gathers a [`Content`] and [`Hud::update`] turns it into a surface patch, sizing
//! and placing every widget. [`Hud::boxes`] is what the editor drags.

mod document;
#[cfg(test)]
mod tests;

use crate::config::Profile;
use crate::editor::{Rect, position};
use crate::map::SIDE;
use crate::module;
use crate::modules::MODULES;
use crate::table::Table;
use crate::widgets::write;
use serde_json::{Map, Value as Json, json};
use std::collections::BTreeMap;

/// Most lines a text widget shows.
pub const LINES: usize = 4;
/// Armor slots and the held item.
pub const GEAR: usize = 5;
pub const EFFECTS: usize = 10;
/// Sidebar rows Bedrock shows.
pub const ROWS: usize = 15;
pub const MARKERS: usize = 16;
/// Keys the keystrokes widget draws: W A S D, both buttons and the space bar.
pub const KEYS: usize = 7;

const LINE_HEIGHT: f32 = 10.0;
const PADDING: f32 = 4.0;
const GEAR_HEIGHT: f32 = 17.0;
const EFFECT_HEIGHT: f32 = 21.0;
/// Room left of a row's text for its icon.
const ICON_ROOM: f32 = 20.0;
const KEY: f32 = 20.0;
const KEY_GAP: f32 = 2.0;
const SPACE_HEIGHT: f32 = 12.0;
/// Side of the minimap, one unit for each cell, and the frame around it.
const MAP: f32 = SIDE as f32;
const MAP_BORDER: f32 = 1.5;
/// How many times larger the large map is.
const LARGE_MAP: f32 = 3.0;
/// Longest text a binding carries, below the host's limit.
const MAX_TEXT: usize = 200;

/// Modules whose widget is only lines of text.
pub const TEXT_WIDGETS: [usize; 13] = [
    module!("fps"),
    module!("cps"),
    module!("combo"),
    module!("reach"),
    module!("coordinates"),
    module!("memory"),
    module!("ping"),
    module!("server"),
    module!("speed"),
    module!("clock"),
    module!("session"),
    module!("hunger"),
    module!("movement"),
];

/// One armor piece or the held item.
#[derive(Clone, Debug, PartialEq)]
pub struct Gear {
    pub identifier: String,
    pub metadata: u32,
    pub text: String,
    pub color: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub name: String,
    pub time: String,
    pub texture: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sidebar {
    pub title: String,
    pub rows: Vec<(String, i32)>,
}

/// A waypoint label pinned to a world position.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub text: String,
    pub position: [f32; 3],
    pub death: bool,
}

/// Everything the widgets show this frame; a widget with nothing to show is hidden.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    /// Lines by module index, for [`TEXT_WIDGETS`].
    pub text: BTreeMap<usize, Vec<String>>,
    /// Whether each key is held, and its caption.
    pub keys: [(bool, String); KEYS],
    pub gear: Vec<Gear>,
    pub effects: Vec<Effect>,
    pub sidebar: Option<Sidebar>,
    pub markers: Vec<Marker>,
    /// The map's cells, and whether it is shown large in the middle of the screen.
    pub map: Option<String>,
    pub large_map: bool,
}

impl Content {
    /// Fills empty widgets with examples, so the editor shows what will appear there.
    fn with_samples(mut self) -> Self {
        let shown = &mut self;
        let samples: [(usize, &[&str]); TEXT_WIDGETS.len()] = [
            (module!("fps"), &["240 FPS"]),
            (module!("cps"), &["8 | 3 CPS"]),
            (module!("combo"), &["4 combo"]),
            (module!("reach"), &["2.84 blocks"]),
            (
                module!("coordinates"),
                &["XYZ 120 64 -380", "N -Z", "Birch Forest"],
            ),
            (module!("memory"), &["1.8 / 15.9 GB"]),
            (module!("ping"), &["32 ms"]),
            (module!("server"), &["play.example.net"]),
            (module!("speed"), &["5.61 m/s"]),
            (module!("clock"), &["18:05"]),
            (module!("session"), &["Session 24:10"]),
            (module!("hunger"), &["Food 18 + 6.2"]),
            (module!("movement"), &["Sprinting"]),
        ];
        for (module, lines) in samples {
            shown
                .text
                .entry(module)
                .or_insert_with(|| lines.iter().map(|line| (*line).to_owned()).collect());
        }
        if shown.gear.is_empty() {
            shown.gear = ["helmet", "chestplate", "leggings", "boots", "sword"]
                .map(|piece| Gear {
                    identifier: format!("minecraft:diamond_{piece}"),
                    metadata: 0,
                    text: "363".into(),
                    color: [0.0, 1.0, 0.25],
                })
                .into();
        }
        if shown.effects.is_empty() {
            shown.effects = [("Speed II", "1:29"), ("Strength", "0:42")]
                .map(|(name, time)| Effect {
                    name: name.into(),
                    time: time.into(),
                    texture: String::new(),
                })
                .into();
        }
        shown.sidebar.get_or_insert_with(|| Sidebar {
            title: "Scoreboard".into(),
            rows: vec![("Kills".into(), 12), ("Map".into(), 3)],
        });
        self
    }
}

/// The editor state the HUD draws.
#[derive(Clone, Copy, Debug, Default)]
pub struct Editing {
    pub guides: [Option<f32>; 2],
}

/// Values last sent to the host, and where every widget was drawn.
#[derive(Debug, Default)]
pub struct Hud {
    sent: Table<Json>,
    changes: Map<String, Json>,
    widths: Table<f32>,
    boxes: Vec<(usize, Rect)>,
    last: Option<Last>,
    /// The font could not be measured, so the next update lays everything out again.
    unmeasured: bool,
}

/// The inputs of the last update; widgets whose inputs did not change are left alone.
#[derive(Debug)]
struct Last {
    profile: Profile,
    refused: Vec<usize>,
    screen: [f32; 2],
    editing: bool,
    content: Content,
}

/// One frame's inputs besides the content.
pub struct Scene<'a> {
    pub profile: &'a Profile,
    pub screen: [f32; 2],
    /// Set while the HUD editor is open.
    pub editing: Option<Editing>,
    /// Modules the server switched off.
    pub refused: &'a [usize],
}

impl Hud {
    /// Forgets what was sent, for a new surface.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The widgets drawn by the last update.
    pub fn boxes(&self) -> &[(usize, Rect)] {
        &self.boxes
    }

    /// The surface with `content` already in it, as `hud.set-surface` takes it.
    pub fn surface(
        &mut self,
        scene: &Scene<'_>,
        content: Content,
        measure: &mut dyn FnMut(&str) -> f32,
    ) -> String {
        self.reset();
        self.sent = document::hidden();
        self.update(scene, content, measure);
        document::surface(&self.sent)
    }

    /// Lays out the widgets that changed and returns the surface patch, or none when nothing
    /// did.
    pub fn update(
        &mut self,
        scene: &Scene<'_>,
        content: Content,
        measure: &mut dyn FnMut(&str) -> f32,
    ) -> Option<String> {
        let editing = scene.editing.is_some();
        let content = if editing {
            content.with_samples()
        } else {
            content
        };
        if self.widths.len() > 512 {
            self.widths.clear();
        }
        self.guides(scene);
        let last = self.last.take();
        let last = last.filter(|_| !std::mem::take(&mut self.unmeasured));
        let moved = last
            .as_ref()
            .is_none_or(|last| last.screen != scene.screen || last.editing != editing);
        let same = |module: usize, content: &dyn Fn(&Content) -> bool| {
            !moved
                && last.as_ref().is_some_and(|last| {
                    last.profile.state(module) == scene.profile.state(module)
                        && last.refused.contains(&module) == scene.refused.contains(&module)
                        && content(&last.content)
                })
        };
        if !same(module!("menu"), &|_| true) {
            let [r, g, b] = scene.profile.color(module!("menu", "text"));
            self.set("#text", json!([r, g, b, 1.0]));
        }
        if !same(module!("crosshair"), &|_| true) {
            self.crosshair(scene);
        }
        for module in TEXT_WIDGETS {
            let lines = content.text.get(&module);
            if !same(module, &|last| last.text.get(&module) == lines) {
                self.text(scene, module, lines.map_or(&[][..], Vec::as_slice), measure);
            }
        }
        if !same(module!("keystrokes"), &|last| last.keys == content.keys) {
            self.keystrokes(scene, &content);
        }
        if !same(module!("armor"), &|last| last.gear == content.gear) {
            self.gear(scene, &content.gear, measure);
        }
        if !same(module!("potions"), &|last| last.effects == content.effects) {
            self.effects(scene, &content.effects, measure);
        }
        if !same(module!("scoreboard"), &|last| {
            last.sidebar == content.sidebar
        }) {
            self.sidebar(scene, content.sidebar.as_ref(), measure);
        }
        if !same(module!("map"), &|last| {
            last.map == content.map && last.large_map == content.large_map
        }) {
            self.map(scene, &content);
        }
        if last
            .as_ref()
            .is_none_or(|last| last.content.markers != content.markers)
        {
            self.markers(&content.markers);
        }
        let profile = match last {
            Some(last) if last.profile == *scene.profile => last.profile,
            _ => scene.profile.clone(),
        };
        self.last = Some(Last {
            profile,
            refused: scene.refused.to_vec(),
            screen: scene.screen,
            editing,
            content,
        });
        let changes = std::mem::take(&mut self.changes);
        (!changes.is_empty()).then(|| {
            let mut patch = json!({});
            patch["binding_changes"] = Json::Object(changes);
            write(&patch)
        })
    }

    fn set(&mut self, name: &str, value: Json) {
        if self.sent.get(name) != Some(&value) {
            self.sent.insert(name.to_owned(), value.clone());
            self.changes.insert(name.to_owned(), value);
        }
    }

    fn set_text(&mut self, name: &str, text: &str) {
        if self.sent.get(name).and_then(Json::as_str) == Some(text) {
            return;
        }
        let clean: String = text
            .chars()
            .filter(|character| !character.is_control())
            .scan(0, |bytes, character| {
                *bytes += character.len_utf8();
                (*bytes <= MAX_TEXT).then_some(character)
            })
            .collect();
        self.set(name, json!(clean));
    }

    /// The measured width of `text`, kept so unchanged text is measured once.
    fn width(&mut self, text: &str, measure: &mut dyn FnMut(&str) -> f32) -> f32 {
        if let Some(width) = self.widths.get(text) {
            return *width;
        }
        let width = measure(text);
        if width <= 0.0 && !text.is_empty() {
            self.unmeasured = true;
            return 0.0;
        }
        self.widths.insert(text.to_owned(), width);
        width
    }

    /// Places a widget, or hides it when `size` is none. Returns whether it is shown.
    fn widget(&mut self, scene: &Scene<'_>, module: usize, size: Option<[f32; 2]>) -> bool {
        self.boxes.retain(|(index, _)| *index != module);
        let id = MODULES[module].id;
        let state = scene.profile.state(module);
        let shown = size.filter(|_| state.enabled && !scene.refused.contains(&module));
        self.set(&format!("#{id}_on"), json!(shown.is_some()));
        let (Some(size), Some(place)) = (shown, state.place) else {
            return false;
        };
        let scale = scene.profile.scale(module);
        let size = size.map(f32::ceil);
        let drawn = size.map(|side| side * scale);
        let at = position(place, drawn, scene.screen);
        self.boxes.push((module, Rect { at, size: drawn }));
        self.set(
            &format!("#{id}_at"),
            json!([rounded(at[0]), rounded(at[1])]),
        );
        self.set(&format!("#{id}_scale"), rounded(scale));
        self.set(&format!("#{id}_w"), rounded(size[0]));
        self.set(&format!("#{id}_h"), rounded(size[1]));
        if let Some(option) = MODULES[module]
            .options
            .iter()
            .position(|spec| spec.id == "plate")
        {
            self.set(
                &format!("#{id}_plate"),
                json!(scene.profile.flag((module, option))),
            );
        }
        true
    }

    /// The editor's outlines and guides.
    fn guides(&mut self, scene: &Scene<'_>) {
        self.set("#edit", json!(scene.editing.is_some()));
        let guides = scene.editing.map_or([None; 2], |editing| editing.guides);
        for (axis, name) in ["x", "y"].into_iter().enumerate() {
            self.set(&format!("#guide_{name}_on"), json!(guides[axis].is_some()));
            if let Some(at) = guides[axis] {
                let mut offset = [0.0, 0.0];
                offset[axis] = at;
                self.set(
                    &format!("#guide_{name}"),
                    json!([rounded(offset[0]), rounded(offset[1])]),
                );
            }
        }
    }

    fn crosshair(&mut self, scene: &Scene<'_>) {
        let profile = scene.profile;
        let module = module!("crosshair");
        let on = profile.on(module) && !scene.refused.contains(&module);
        self.set("#cross_on", json!(on));
        if on {
            let style = profile.choice(module!("crosshair", "style"));
            let length = profile.number(module!("crosshair", "size"));
            let gap = profile.number(module!("crosshair", "gap"));
            let thickness = profile.number(module!("crosshair", "width"));
            let [r, g, b] = profile.color(module!("crosshair", "color"));
            self.set("#cross_lines", json!(style <= 1));
            self.set("#cross_dot", json!(style == 1 || style == 2));
            self.set("#cross_ring", json!(style == 3));
            self.set("#cross_color", json!([r, g, b, 1.0]));
            self.set("#cross_length", rounded(length));
            self.set("#cross_width", rounded(thickness));
            self.set("#cross_dot_size", rounded(thickness.max(1.0) * 1.5));
            self.set("#cross_ring_size", rounded((gap + length) * 2.0));
            let reach = rounded(gap + length / 2.0);
            let back = rounded(-(gap + length / 2.0));
            self.set("#cross_up", json!([0, back]));
            self.set("#cross_down", json!([0, reach]));
            self.set("#cross_left", json!([back, 0]));
            self.set("#cross_right", json!([reach, 0]));
        }
    }

    fn text(
        &mut self,
        scene: &Scene<'_>,
        module: usize,
        lines: &[String],
        measure: &mut dyn FnMut(&str) -> f32,
    ) {
        let lines = &lines[..lines.len().min(LINES)];
        let shown = scene.profile.on(module) && !lines.is_empty();
        let size = shown.then(|| {
            let width = lines
                .iter()
                .map(|line| self.width(line, measure))
                .fold(0.0, f32::max);
            [
                width + PADDING * 2.0,
                lines.len() as f32 * LINE_HEIGHT + PADDING * 2.0 - 2.0,
            ]
        });
        if self.widget(scene, module, size) {
            let id = MODULES[module].id;
            for line in 0..lines_of(module) {
                let text = lines.get(line).map_or("", String::as_str);
                self.set_text(&format!("#{id}_{line}"), text);
            }
        }
    }

    fn keystrokes(&mut self, scene: &Scene<'_>, content: &Content) {
        let module = module!("keystrokes");
        let mouse = scene.profile.flag(module!("keystrokes", "mouse"));
        let space = scene.profile.flag(module!("keystrokes", "space"));
        let row = KEY + KEY_GAP;
        let mut height = row * 2.0;
        let mouse_at = height;
        height += if mouse { row } else { 0.0 };
        let space_at = height;
        height += if space { SPACE_HEIGHT + KEY_GAP } else { 0.0 };
        let size = [KEY * 3.0 + KEY_GAP * 2.0, height - KEY_GAP];
        if !self.widget(scene, module, Some(size)) {
            return;
        }
        self.set("#keys_mouse", json!(mouse));
        self.set("#keys_mouse_at", json!([0, mouse_at]));
        self.set("#keys_space", json!(space));
        self.set("#keys_space_at", json!([0, space_at]));
        let [r, g, b] = scene.profile.color(module!("keystrokes", "color"));
        for (key, (held, caption)) in content.keys.iter().enumerate() {
            let (plate, text) = if *held {
                (json!([r, g, b, 0.8]), json!([0, 0, 0, 1]))
            } else {
                (json!([0, 0, 0, 0.45]), json!([r, g, b, 1.0]))
            };
            self.set_text(&format!("#key_{key}_name"), caption);
            self.set(&format!("#key_{key}"), plate);
            self.set(&format!("#key_{key}_text"), text);
        }
    }

    fn gear(&mut self, scene: &Scene<'_>, gear: &[Gear], measure: &mut dyn FnMut(&str) -> f32) {
        let module = module!("armor");
        let gear = &gear[..gear.len().min(GEAR)];
        let shown = scene.profile.on(module) && !gear.is_empty();
        let size = shown.then(|| {
            let width = gear
                .iter()
                .map(|piece| self.width(&piece.text, measure))
                .fold(0.0, f32::max);
            [ICON_ROOM + width, gear.len() as f32 * GEAR_HEIGHT]
        });
        if !self.widget(scene, module, size) {
            return;
        }
        for row in 0..GEAR {
            self.set(&format!("#gear_{row}_on"), json!(row < gear.len()));
            let Some(piece) = gear.get(row) else { continue };
            self.set(
                &format!("#gear_{row}"),
                json!({"item":{"identifier":piece.identifier,"metadata":piece.metadata}}),
            );
            self.set_text(&format!("#gear_{row}_text"), &piece.text);
            let [r, g, b] = piece.color;
            self.set(
                &format!("#gear_{row}_color"),
                json!([rounded(r), rounded(g), rounded(b), 1.0]),
            );
        }
    }

    fn effects(
        &mut self,
        scene: &Scene<'_>,
        effects: &[Effect],
        measure: &mut dyn FnMut(&str) -> f32,
    ) {
        let module = module!("potions");
        let effects = &effects[..effects.len().min(EFFECTS)];
        let shown = scene.profile.on(module) && !effects.is_empty();
        let size = shown.then(|| {
            let mut width = 0.0_f32;
            for effect in effects {
                width = width
                    .max(self.width(&effect.name, measure))
                    .max(self.width(&effect.time, measure));
            }
            [
                ICON_ROOM + 2.0 + width,
                effects.len() as f32 * EFFECT_HEIGHT,
            ]
        });
        if !self.widget(scene, module, size) {
            return;
        }
        for row in 0..EFFECTS {
            self.set(&format!("#effect_{row}_on"), json!(row < effects.len()));
            let Some(effect) = effects.get(row) else {
                continue;
            };
            self.set_text(&format!("#effect_{row}_name"), &effect.name);
            self.set_text(&format!("#effect_{row}_time"), &effect.time);
            self.set(
                &format!("#effect_{row}_icon_on"),
                json!(!effect.texture.is_empty()),
            );
            if !effect.texture.is_empty() {
                self.set(&format!("#effect_{row}_icon"), json!(effect.texture));
            }
        }
    }

    fn sidebar(
        &mut self,
        scene: &Scene<'_>,
        sidebar: Option<&Sidebar>,
        measure: &mut dyn FnMut(&str) -> f32,
    ) {
        let module = module!("scoreboard");
        let scores = scene.profile.flag(module!("scoreboard", "scores"));
        let hidden = scene.profile.flag(module!("scoreboard", "hide"));
        let sidebar = sidebar.filter(|_| scene.profile.on(module) && !hidden);
        let size = sidebar.map(|sidebar| {
            let mut width = self.width(&sidebar.title, measure);
            for (label, score) in sidebar.rows.iter().take(ROWS) {
                let mut row = self.width(label, measure);
                if scores {
                    row += self.width(&score.to_string(), measure) + 8.0;
                }
                width = width.max(row);
            }
            let lines = 1 + sidebar.rows.len().min(ROWS);
            [
                width + PADDING * 2.0,
                lines as f32 * LINE_HEIGHT + PADDING * 2.0,
            ]
        });
        if !self.widget(scene, module, size) {
            return;
        }
        let Some(sidebar) = sidebar else { return };
        self.set_text("#sidebar_title", &sidebar.title);
        for row in 0..ROWS {
            let (label, score) = match sidebar.rows.get(row) {
                Some((label, score)) if scores => (label.as_str(), score.to_string()),
                Some((label, _)) => (label.as_str(), String::new()),
                None => ("", String::new()),
            };
            self.set_text(&format!("#sidebar_{row}"), label);
            self.set_text(&format!("#sidebar_{row}_score"), &score);
        }
    }

    fn map(&mut self, scene: &Scene<'_>, content: &Content) {
        let module = module!("map");
        let large = content.large_map && !scene.refused.contains(&module);
        self.set("#map_large", json!(large));
        let small = scene.editing.is_some() || (content.map.is_some() && !large);
        let side = MAP + MAP_BORDER * 2.0;
        let shown = self.widget(scene, module, small.then_some([side; 2]));
        if let Some(cells) = content.map.as_ref().filter(|_| shown || large) {
            self.set("#map", json!({ "cells": cells }));
        }
    }

    fn markers(&mut self, markers: &[Marker]) {
        for index in 0..MARKERS {
            let marker = markers.get(index);
            self.set(&format!("#marker_{index}_on"), json!(marker.is_some()));
            let Some(marker) = marker else { continue };
            self.set(
                &format!("#marker_{index}"),
                json!({"project":{"world":marker.position.map(rounded)}}),
            );
            self.set_text(&format!("#marker_{index}_text"), &marker.text);
            let color = if marker.death {
                json!([1.0, 0.3, 0.3, 1.0])
            } else {
                json!([0.3, 0.9, 1.0, 1.0])
            };
            self.set(&format!("#marker_{index}_color"), color);
        }
    }
}

/// Lines a text widget's document has room for.
fn lines_of(module: usize) -> usize {
    if module == module!("coordinates") {
        LINES
    } else {
        1
    }
}

fn rounded(value: f32) -> Json {
    json!((f64::from(value) * 100.0).round() / 100.0)
}
