//! Every built-in Flarial-style module and its settings.
//!
//! Modules are data: the mod menu, HUD editor, profiles and Flarial import all work from this
//! table, and the HUD / renderer / gameplay code reads settings by key.

use crate::qol::keybinds::Chord;
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Hud,
    Combat,
    Visual,
    World,
    Replay,
}

impl Category {
    pub const ALL: [Self; 5] = [Self::Hud, Self::Combat, Self::Visual, Self::World, Self::Replay];
    pub fn label(self) -> &'static str {
        match self {
            Self::Hud => "HUD",
            Self::Combat => "PvP / Combat",
            Self::Visual => "Render / Visuals",
            Self::World => "World / Litematica",
            Self::Replay => "Replay",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    Toggle(bool),
    Slider { value: f32, min: f32, max: f32 },
    /// RGBA plus "cycle through the rainbow".
    Color { rgba: [u8; 4], chroma: bool },
    Choice { index: usize, options: &'static [&'static str] },
    Text(String),
    /// 15x15 crosshair bitmap, one row per entry.
    Pixels([u16; 15]),
}

#[derive(Clone, Debug)]
pub struct Module {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub category: Category,
    pub enabled: bool,
    pub favorite: bool,
    pub hud: bool,
    pub settings: Vec<(&'static str, &'static str, Setting)>,
    pub keybind: Option<Chord>,
    defaults: Vec<Setting>,
    default_on: bool,
}

const fn slider(value: f32, min: f32, max: f32) -> Setting {
    Setting::Slider { value, min, max }
}
const fn color(r: u8, g: u8, b: u8, a: u8) -> Setting {
    Setting::Color { rgba: [r, g, b, a], chroma: false }
}

impl Module {
    fn new(id: &'static str, name: &'static str, category: Category, on: bool, description: &'static str, settings: Vec<(&'static str, &'static str, Setting)>) -> Self {
        let defaults = settings.iter().map(|s| s.2.clone()).collect();
        Self { id, name, description, category, enabled: on, favorite: false, hud: false, settings, keybind: None, defaults, default_on: on }
    }

    /// A HUD widget anchored at a fraction of the screen, with the shared style settings.
    fn hud(id: &'static str, name: &'static str, on: bool, pos: (f32, f32), description: &'static str, extra: Vec<(&'static str, &'static str, Setting)>) -> Self {
        let mut s = vec![
            ("x", "Position X", slider(pos.0, 0.0, 1.0)),
            ("y", "Position Y", slider(pos.1, 0.0, 1.0)),
            ("scale", "Scale", slider(1.0, 0.5, 3.0)),
            ("color", "Text color", color(255, 255, 255, 255)),
            ("background", "Background", color(0, 0, 0, 110)),
            ("radius", "Border radius", slider(4.0, 0.0, 20.0)),
            ("shadow", "Text shadow", Setting::Toggle(true)),
        ];
        s.extend(extra);
        Self { hud: true, ..Self::new(id, name, Category::Hud, on, description, s) }
    }

    pub fn setting(&self, key: &str) -> Option<&Setting> {
        self.settings.iter().find(|s| s.0 == key).map(|s| &s.2)
    }
    pub fn setting_mut(&mut self, key: &str) -> Option<&mut Setting> {
        self.settings.iter_mut().find(|s| s.0 == key).map(|s| &mut s.2)
    }
    pub fn f(&self, key: &str) -> f32 {
        if let Some(Setting::Slider { value, .. }) = self.setting(key) { *value } else { 0.0 }
    }
    pub fn on(&self, key: &str) -> bool {
        matches!(self.setting(key), Some(Setting::Toggle(true)))
    }
    pub fn choice(&self, key: &str) -> usize {
        if let Some(Setting::Choice { index, .. }) = self.setting(key) { *index } else { 0 }
    }
    pub fn text(&self, key: &str) -> &str {
        if let Some(Setting::Text(t)) = self.setting(key) { t } else { "" }
    }
    /// Colour at `time` seconds, applying chroma cycling.
    pub fn color(&self, key: &str, time: f64) -> [u8; 4] {
        match self.setting(key) {
            Some(Setting::Color { rgba, chroma: false }) => *rgba,
            Some(Setting::Color { rgba, chroma: true }) => {
                let [r, g, b] = hue((time * 0.2).fract() as f32);
                [r, g, b, rgba[3]]
            }
            _ => [255; 4],
        }
    }
    pub fn reset(&mut self) {
        for (s, d) in self.settings.iter_mut().zip(&self.defaults) {
            s.2 = d.clone();
        }
        self.enabled = self.default_on;
        self.keybind = None;
    }

    fn save(&self) -> Value {
        let mut s = Map::new();
        for (k, _, v) in &self.settings {
            let v = match v {
                Setting::Toggle(b) => json!(b),
                Setting::Slider { value, .. } => json!(value),
                Setting::Color { rgba, chroma } => json!({ "rgba": rgba, "chroma": chroma }),
                Setting::Choice { index, options } => json!(options[*index]),
                Setting::Text(t) => json!(t),
                Setting::Pixels(p) => json!(p),
            };
            s.insert((*k).into(), v);
        }
        json!({ "enabled": self.enabled, "favorite": self.favorite, "keybind": self.keybind, "settings": s })
    }

    /// Applies saved values, ignoring anything malformed or out of range.
    fn load(&mut self, v: &Value) {
        if let Some(b) = v.get("enabled").and_then(Value::as_bool) {
            self.enabled = b;
        }
        if let Some(b) = v.get("favorite").and_then(Value::as_bool) {
            self.favorite = b;
        }
        self.keybind = v.get("keybind").and_then(|k| serde_json::from_value(k.clone()).ok()).unwrap_or_default();
        for (k, _, s) in &mut self.settings {
            if let Some(v) = v.get("settings").and_then(|s| s.get(*k)) {
                apply(s, v);
            }
        }
    }
}

fn apply(s: &mut Setting, v: &Value) {
    match s {
        Setting::Toggle(b) => *b = v.as_bool().unwrap_or(*b),
        Setting::Slider { value, min, max } => {
            if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
                *value = (n as f32).clamp(*min, *max);
            }
        }
        Setting::Color { rgba, chroma } => {
            if let Some(c) = v.get("rgba").and_then(|c| serde_json::from_value(c.clone()).ok()) {
                *rgba = c;
            }
            *chroma = v.get("chroma").and_then(Value::as_bool).unwrap_or(*chroma);
        }
        Setting::Choice { index, options } => {
            if let Some(i) = v.as_str().and_then(|n| options.iter().position(|o| *o == n)) {
                *index = i;
            }
        }
        Setting::Text(t) => {
            if let Some(n) = v.as_str() {
                *t = n.chars().take(256).collect();
            }
        }
        Setting::Pixels(p) => {
            if let Ok(n) = serde_json::from_value(v.clone()) {
                *p = n;
            }
        }
    }
}

pub fn hue(h: f32) -> [u8; 3] {
    let f = |o: f32| {
        let k = (o + h * 6.0) % 6.0;
        ((1.0 - k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0) as u8
    };
    [f(5.0), f(3.0), f(1.0)]
}

pub const CROSSHAIRS: [(&str, [u16; 15]); 5] = {
    const C: u16 = 1 << 7;
    [
        ("Plus", [0, 0, 0, C, C, C, C, 0x0ff8, C, C, C, C, 0, 0, 0]),
        ("Dot", [0, 0, 0, 0, 0, 0, 0x01c0, 0x01c0, 0x01c0, 0, 0, 0, 0, 0, 0]),
        ("Gap", [0, 0, C, C, C, 0, 0, 0x1c1c, 0, 0, C, C, C, 0, 0]),
        ("X", [0, 0, 0, 0x0808, 0x0410, 0x0220, 0x0140, C, 0x0140, 0x0220, 0x0410, 0x0808, 0, 0, 0]),
        ("Circle", [0, 0, 0, 0x03e0, 0x0410, 0x0808, 0x0808, 0x0888, 0x0808, 0x0808, 0x0410, 0x03e0, 0, 0, 0]),
    ]
};

fn table() -> Vec<Module> {
    use Category::{Combat, Replay, Visual, World};
    use Setting::{Choice, Pixels, Text, Toggle};
    let fmt = |t: &str| ("format", "Format", Text(t.into()));
    vec![
        Module::hud("fps", "FPS Counter", true, (0.01, 0.02), "Frames per second.", vec![fmt("{} FPS")]),
        Module::hud("cps", "CPS Counter", true, (0.01, 0.07), "Clicks per second for both buttons, with peak.", vec![("peak", "Show peak", Toggle(true))]),
        Module::hud("keystrokes", "Keystrokes", true, (0.01, 0.55), "WASD, space and mouse buttons.", vec![
            ("pressed", "Pressed color", color(255, 255, 255, 150)),
            ("mouse", "Show mouse buttons", Toggle(true)),
            ("space", "Show space bar", Toggle(true)),
        ]),
        Module::hud("combo", "Combo Counter", false, (0.46, 0.60), "Consecutive hits without being hit back.", vec![fmt("{} combo")]),
        Module::hud("reach", "Reach Display", false, (0.46, 0.65), "Distance of your last hit.", vec![fmt("{} blocks")]),
        Module::hud("armor", "Armor HUD", true, (0.62, 0.88), "Armor and held item durability.", vec![
            ("percent", "Show percent", Toggle(true)),
            ("vertical", "Vertical", Toggle(false)),
        ]),
        Module::hud("potions", "Potion Effects", true, (0.88, 0.30), "Active effects with remaining time.", vec![]),
        Module::hud("coords", "Coordinates", true, (0.01, 0.12), "Position, biome and facing.", vec![
            ("biome", "Show biome", Toggle(true)),
            ("direction", "Show direction", Toggle(true)),
            ("nether", "Show nether coordinates", Toggle(false)),
        ]),
        Module::hud("ping", "Ping & Server", true, (0.01, 0.26), "Latency and server address.", vec![("address", "Show address", Toggle(false))]),
        Module::hud("speed", "Speedometer", false, (0.01, 0.31), "Horizontal speed in blocks per second.", vec![fmt("{} BPS")]),
        Module::hud("paperdoll", "Paperdoll", false, (0.03, 0.70), "Live preview of your character.", vec![]),
        Module::hud("clock", "Clock & Memory", false, (0.86, 0.02), "UTC time and memory use.", vec![("memory", "Show memory", Toggle(true))]),
        Module::hud("scoreboard", "Scoreboard", true, (0.84, 0.42), "Custom sidebar.", vec![("numbers", "Show scores", Toggle(true))]),
        Module::hud("tablist", "Tab List", true, (0.40, 0.04), "Player list shown while Tab is held.", vec![
            ("count", "Show player count", Toggle(true)),
            ("self", "Highlight yourself", Toggle(true)),
        ]),
        Module::new("toggle_sprint", "Toggle Sprint", Combat, true, "Sprint without holding the key.", vec![("indicator", "Show indicator", Toggle(true))]),
        Module::new("toggle_sneak", "Toggle Sneak", Combat, false, "Sneak stays on until pressed again.", vec![]),
        Module::new("hit_color", "Hit Color", Combat, false, "Tint for hurt entities.", vec![("color", "Color", color(255, 0, 0, 120))]),
        Module::new("particles", "Particle Multiplier", Combat, false, "More hit and break particles.", vec![("amount", "Multiplier", slider(2.0, 1.0, 5.0))]),
        Module::new("item_physics", "Item Physics", Combat, false, "Dropped items lie flat instead of spinning.", vec![("mode", "Style", Choice { index: 1, options: &["2D", "3D"] })]),
        Module::new("crosshair", "Crosshair Editor", Combat, false, "Draw your own crosshair.", vec![
            ("pixels", "Design", Pixels(CROSSHAIRS[0].1)),
            ("color", "Color", color(255, 255, 255, 230)),
            ("scale", "Scale", slider(1.0, 0.5, 4.0)),
            ("highlight", "Color when aiming at an entity", color(255, 60, 60, 255)),
        ]),
        Module::new("auto_gg", "Chat Macros", Combat, false, "Sends a message when a game starts, ends or you win. Off on strict servers.", vec![
            ("gg", "On game end", Text("gg".into())),
            ("gl", "On game start", Text("glhf".into())),
            ("tip", "On win", Text("wp all".into())),
        ]),
        Module::new("freelook", "Freelook", Combat, true, "Hold to look around your character; only the camera turns.", vec![("distance", "Camera distance", slider(4.0, 1.0, 12.0))]),
        Module::new("zoom", "Zoom", Combat, true, "Hold to zoom, scroll to adjust.", vec![
            ("factor", "Zoom factor", slider(4.0, 1.5, 30.0)),
            ("smooth", "Smooth", Toggle(true)),
            ("cinematic", "Slow the mouse", Toggle(true)),
        ]),
        Module::new("fullbright", "Fullbright", Visual, false, "Raises the minimum light level.", vec![("gamma", "Gamma", slider(1.0, 0.0, 1.0))]),
        Module::new("dynamic_light", "Dynamic Lighting", Visual, true, "Held light sources glow.", vec![("range", "Range", slider(12.0, 4.0, 15.0))]),
        Module::new("no_hurt_cam", "No Hurt Cam", Visual, false, "Reduces the damage tilt.", vec![("strength", "Tilt strength", slider(0.0, 0.0, 1.0))]),
        Module::new("view_bob", "View Bobbing", Visual, true, "Walking camera motion.", vec![("strength", "Strength", slider(1.0, 0.0, 2.0))]),
        Module::new("motion_blur", "Motion Blur", Visual, false, "Blends the previous frame.", vec![("strength", "Strength", slider(0.4, 0.05, 0.9))]),
        Module::new("block_outline", "Block Outline", Visual, true, "Outline and overlay of the targeted block.", vec![
            ("color", "Outline", color(0, 0, 0, 200)),
            ("fill", "Overlay", color(255, 255, 255, 0)),
        ]),
        Module::new("custom_sky", "Custom Sky", Visual, false, "Your own sky colors.", vec![("top", "Zenith", color(60, 20, 120, 255)), ("horizon", "Horizon", color(250, 130, 90, 255))]),
        Module::new("time_changer", "Time Changer", Visual, false, "Client-side time of day.", vec![("time", "Time", slider(6000.0, 0.0, 24000.0))]),
        Module::new("weather", "Weather Changer", Visual, false, "Client-side weather.", vec![("rain", "Rain", slider(0.0, 0.0, 1.0))]),
        Module::new("hitboxes", "Hitboxes", Visual, false, "Entity hitboxes (F3 + B).", vec![("color", "Color", color(255, 255, 255, 255))]),
        Module::new("chunk_borders", "Chunk Borders", Visual, false, "Chunk grid (F3 + G).", vec![("color", "Color", color(255, 230, 60, 200))]),
        Module::new("waypoints", "Waypoints", Visual, true, "Beacon beams and death markers.", vec![("beam", "Show beams", Toggle(true)), ("death", "Mark deaths", Toggle(true))]),
        Module { hud: true, ..Module::new("minimap", "Minimap", Visual, true, "Top-down map of loaded chunks.", vec![
            ("x", "Position X", slider(0.86, 0.0, 1.0)),
            ("y", "Position Y", slider(0.08, 0.0, 1.0)),
            ("scale", "Scale", slider(1.0, 0.5, 3.0)),
            ("zoom", "Blocks across", slider(96.0, 32.0, 256.0)),
            ("color", "Text color", color(255, 255, 255, 255)),
            ("background", "Background", color(0, 0, 0, 150)),
            ("radius", "Border radius", slider(6.0, 0.0, 20.0)),
        ]) },
        Module::new("discord", "Discord Rich Presence", Visual, false, "Shows that you are playing (Windows).", vec![
            ("app_id", "Discord application ID", Text(String::new())),
            ("server", "Show server address", Toggle(false)),
        ]),
        Module { category: World, ..Module::hud("materials", "Material List", false, (0.80, 0.55), "Missing blocks for the placed schematic.", vec![("rows", "Rows", slider(8.0, 1.0, 20.0))]) },
        Module::new("schematic", "Schematic Hologram", World, true, "Color-coded placement validation.", vec![
            ("opacity", "Opacity", slider(0.6, 0.1, 1.0)),
            ("range", "Range", slider(32.0, 8.0, 96.0)),
            ("extra", "Show extra blocks", Toggle(true)),
        ]),
        Module::new("easy_place", "Easy Place", World, false, "Places the block the schematic expects. Your own worlds only.", vec![]),
        Module { category: Replay, ..Module::hud("recording", "Recording Indicator", true, (0.48, 0.01), "Shown while a replay is recorded.", vec![]) },
        Module::new("camera_path", "Camera Path Preview", Replay, true, "Draws the keyframe spline in the replay viewer.", vec![("color", "Color", color(255, 140, 26, 255))]),
    ]
}

#[derive(Clone, Debug)]
pub struct Suite {
    pub modules: Vec<Module>,
}
impl Default for Suite {
    fn default() -> Self {
        Self { modules: table() }
    }
}

/// Flarial names its modules by display name; these differ from ours.
const FLARIAL: &[(&str, &str)] = &[
    ("fps", "FPS"), ("cps", "CPS"), ("keystrokes", "Keystrokes"), ("combo", "Combo Counter"), ("reach", "Reach Counter"),
    ("armor", "ArmorHUD"), ("potions", "Potion HUD"), ("coords", "Coordinates"), ("ping", "Ping Counter"), ("speed", "Speed Display"),
    ("paperdoll", "Java Dynamic Paperdoll"), ("clock", "Time"), ("tablist", "Tab List"), ("toggle_sprint", "Toggle Sprint"),
    ("toggle_sneak", "Toggle Sneak"), ("hit_color", "Hurt Color"), ("item_physics", "Item Physics"), ("crosshair", "Custom Crosshair"),
    ("auto_gg", "Auto GG"), ("freelook", "FreeLook"), ("zoom", "Zoom"), ("fullbright", "Fullbright"), ("no_hurt_cam", "No Hurt Cam"),
    ("motion_blur", "Motion Blur"), ("block_outline", "Block Outline"), ("time_changer", "Time Changer"), ("weather", "Weather Changer"),
    ("hitboxes", "Hitbox"), ("waypoints", "Waypoints"),
];

impl Suite {
    pub fn get(&self, id: &str) -> Option<&Module> {
        self.modules.iter().find(|m| m.id == id)
    }
    pub fn get_mut(&mut self, id: &str) -> Option<&mut Module> {
        self.modules.iter_mut().find(|m| m.id == id)
    }
    /// The module only when it is switched on.
    pub fn active(&self, id: &str) -> Option<&Module> {
        self.get(id).filter(|m| m.enabled)
    }
    pub fn toggle(&mut self, id: &str) {
        if let Some(m) = self.get_mut(id) {
            m.enabled = !m.enabled;
        }
    }

    pub fn save(&self) -> Value {
        Value::Object(self.modules.iter().map(|m| (m.id.to_string(), m.save())).collect())
    }
    pub fn load(&mut self, v: &Value) {
        for m in &mut self.modules {
            if let Some(v) = v.get(m.id) {
                m.load(v);
            }
        }
    }

    /// Flat `{"Module Name": {"enabled": .., ...}}` document in Flarial's style.
    pub fn to_flarial(&self) -> Value {
        let mut out = Map::new();
        for (id, name) in FLARIAL {
            let Some(m) = self.get(id) else { continue };
            let mut o = Map::from_iter([("enabled".to_string(), json!(m.enabled))]);
            if m.hud {
                o.insert("percentageX".into(), json!(m.f("x")));
                o.insert("percentageY".into(), json!(m.f("y")));
                o.insert("uiscale".into(), json!(m.f("scale")));
                o.insert("rounding".into(), json!(m.f("radius")));
            }
            for (k, _, s) in &m.settings {
                if let Setting::Color { rgba: [r, g, b, a], chroma } = s {
                    let k = match *k {
                        "color" => "text",
                        "background" => "bg",
                        k => k,
                    };
                    o.insert(format!("{k}Color"), json!(format!("{r:02x}{g:02x}{b:02x}")));
                    o.insert(format!("{k}Opacity"), json!(f32::from(*a) / 255.0));
                    o.insert(format!("{k}RGB"), json!(chroma));
                }
            }
            out.insert((*name).into(), o.into());
        }
        Value::Object(out)
    }

    /// Reads the parts of a Flarial config that have an equivalent here.
    pub fn from_flarial(&mut self, v: &Value) {
        for (id, name) in FLARIAL {
            let (Some(o), Some(m)) = (v.get(*name), self.get_mut(id)) else { continue };
            if let Some(b) = o.get("enabled").and_then(|b| b.as_bool().or(b.as_str().map(|s| s == "true"))) {
                m.enabled = b;
            }
            for (theirs, ours) in [("percentageX", "x"), ("percentageY", "y"), ("uiscale", "scale"), ("rounding", "radius")] {
                if let (Some(v), Some(s)) = (o.get(theirs), m.setting_mut(ours)) {
                    apply(s, v);
                }
            }
            for (k, _, s) in &mut m.settings {
                let Setting::Color { rgba, chroma } = s else { continue };
                let k = match *k {
                    "color" => "text",
                    "background" => "bg",
                    k => k,
                };
                if let Some(c) = o.get(format!("{k}Color")).and_then(Value::as_str).and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok()) {
                    [_, rgba[0], rgba[1], rgba[2]] = c.to_be_bytes();
                }
                if let Some(a) = o.get(format!("{k}Opacity")).and_then(Value::as_f64) {
                    rgba[3] = (a.clamp(0.0, 1.0) * 255.0) as u8;
                }
                if let Some(c) = o.get(format!("{k}RGB")).and_then(Value::as_bool) {
                    *chroma = c;
                }
            }
        }
    }
}

/// Game-phase detection for the chat macros.
pub fn chat_macro<'a>(m: &'a Module, message: &str) -> Option<&'a str> {
    let t = crate::util::strip_format(message).to_lowercase();
    let any = |w: &[&str]| w.iter().any(|w| t.contains(w));
    let text = if any(&["you won", "you win", "victory"]) {
        m.text("tip")
    } else if any(&["game over", "has won the game", "won the game", "game ended"]) {
        m.text("gg")
    } else if any(&["game started", "the game has begun", "match started"]) {
        m.text("gl")
    } else {
        ""
    };
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_settings_round_trip() {
        let mut s = Suite::default();
        let ids: std::collections::HashSet<_> = s.modules.iter().map(|m| m.id).collect();
        assert_eq!(ids.len(), s.modules.len());
        *s.get_mut("fps").unwrap().setting_mut("x").unwrap() = Setting::Slider { value: 0.33, min: 0.0, max: 1.0 };
        *s.get_mut("item_physics").unwrap().setting_mut("mode").unwrap() = Setting::Choice { index: 0, options: &["2D", "3D"] };
        let mut t = Suite::default();
        t.load(&s.save());
        assert_eq!(t.get("fps").unwrap().f("x"), 0.33);
        assert_eq!(t.get("item_physics").unwrap().choice("mode"), 0);
        t.load(&json!({ "fps": { "settings": { "x": 99.0, "color": "junk" } }, "nope": 1 }));
        assert_eq!(t.get("fps").unwrap().f("x"), 1.0);
        t.get_mut("fps").unwrap().reset();
        assert_eq!(t.get("fps").unwrap().f("x"), 0.01);
    }

    #[test]
    fn flarial_round_trip() {
        let mut s = Suite::default();
        s.get_mut("fps").unwrap().enabled = false;
        *s.get_mut("fps").unwrap().setting_mut("color").unwrap() = Setting::Color { rgba: [1, 2, 3, 255], chroma: true };
        let mut t = Suite::default();
        t.from_flarial(&s.to_flarial());
        let m = t.get("fps").unwrap();
        assert!(!m.enabled);
        assert_eq!(m.setting("color"), Some(&Setting::Color { rgba: [1, 2, 3, 255], chroma: true }));
    }

    #[test]
    fn hues() {
        assert_eq!(hue(0.0), [255, 0, 0]);
        assert_eq!(hue(1.0 / 3.0), [0, 255, 0]);
        assert_eq!(hue(2.0 / 3.0), [0, 0, 255]);
    }
}
