//! Client configuration (`minecraftpe/rustbedrock.json`) plus the official `options.txt`.

use crate::physics::profiles::ServerProfile;
use crate::qol::keybinds::Keybinds;
use crate::storage::paths::{Paths, write_atomic};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_RENDER_DISTANCE: u32 = 64;
pub const MAX_LOD_DISTANCE: u32 = 4096;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub username: String,
    /// Stable random device id sent to Minecraft services.
    pub device_id: uuid::Uuid,
    pub eula_accepted: bool,
    /// Full-detail distance in chunks (4-64).
    pub render_distance: u32,
    /// LOD horizon in chunks (0 = off, up to 4096).
    pub lod_distance: u32,
    pub fov: f32,
    pub sensitivity: f32,
    pub vsync: bool,
    pub gui_scale: f32,
    pub shader_pack: Option<String>,
    /// Per shader-pack option overrides.
    pub shader_options: BTreeMap<String, BTreeMap<String, String>>,
    /// Active resource pack folder/file names, highest priority first.
    pub resource_packs: Vec<String>,
    pub skin: Option<String>,
    pub cape: Option<String>,
    pub slim_arms: bool,
    /// Empty disables cosmetic sync.
    pub cosmetic_relay_url: String,
    pub default_profile: ServerProfile,
    pub server_profiles: BTreeMap<String, ServerProfile>,
    pub keybinds: Keybinds,
    pub record_replays: bool,
    pub profile: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            username: "Player".into(),
            device_id: uuid::Uuid::new_v4(),
            eula_accepted: false,
            render_distance: if cfg!(target_os = "android") { 8 } else { 12 },
            lod_distance: if cfg!(target_os = "android") { 128 } else { 512 },
            fov: 70.0,
            sensitivity: 0.5,
            vsync: true,
            gui_scale: 1.0,
            shader_pack: None,
            shader_options: BTreeMap::new(),
            resource_packs: Vec::new(),
            skin: None,
            cape: None,
            slim_arms: false,
            cosmetic_relay_url: String::new(),
            default_profile: ServerProfile::StrictSafe,
            server_profiles: BTreeMap::new(),
            keybinds: Keybinds::default(),
            record_replays: false,
            profile: "default".into(),
        }
    }
}

impl Config {
    pub fn load(paths: &Paths) -> Self {
        let mut cfg: Self = match std::fs::read(paths.client_config()) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                log::error!("rustbedrock.json is invalid ({e}); keeping a backup and using defaults");
                let _ = std::fs::copy(paths.client_config(), paths.client_config().with_extension("json.bad"));
                Self::default()
            }),
            Err(_) => Self::default(),
        };
        if let Ok(text) = std::fs::read_to_string(paths.options()) {
            cfg.apply_options(&Options::parse(&text));
        }
        cfg.clamp();
        cfg
    }

    pub fn clamp(&mut self) {
        self.render_distance = self.render_distance.clamp(4, MAX_RENDER_DISTANCE);
        self.lod_distance = self.lod_distance.min(MAX_LOD_DISTANCE);
        self.fov = self.fov.clamp(30.0, 120.0);
        self.sensitivity = self.sensitivity.clamp(0.0, 1.0);
        self.gui_scale = self.gui_scale.clamp(0.5, 3.0);
    }

    pub fn save(&self, paths: &Paths) -> anyhow::Result<()> {
        write_atomic(&paths.client_config(), &serde_json::to_vec_pretty(self)?)?;
        let mut options = Options::parse(&std::fs::read_to_string(paths.options()).unwrap_or_default());
        self.write_options(&mut options);
        write_atomic(&paths.options(), options.to_text().as_bytes())?;
        Ok(())
    }

    fn apply_options(&mut self, o: &Options) {
        if let Some(v) = o.get("mp_username").filter(|v| !v.is_empty()) {
            self.username = v.into();
        }
        if let Some(v) = o.get("gfx_field_of_view").and_then(|v| v.parse().ok()) {
            self.fov = v;
        }
        if let Some(v) = o.get("gfx_viewdistance").and_then(|v| v.parse::<u32>().ok()) {
            self.render_distance = v / 16;
        }
        if let Some(v) = o.get("ctrl_sensitivity2_mouse").and_then(|v| v.parse().ok()) {
            self.sensitivity = v;
        }
        if let Some(v) = o.get("gfx_vsync") {
            self.vsync = v != "0";
        }
    }

    fn write_options(&self, o: &mut Options) {
        o.set("mp_username", &self.username);
        o.set("gfx_field_of_view", &self.fov.to_string());
        o.set("gfx_viewdistance", &(self.render_distance * 16).to_string());
        o.set("ctrl_sensitivity2_mouse", &self.sensitivity.to_string());
        o.set("gfx_vsync", if self.vsync { "1" } else { "0" });
    }

    pub fn profile_for(&self, server: &str) -> ServerProfile {
        self.server_profiles.get(server).copied().unwrap_or(self.default_profile)
    }
}

/// `options.txt`: `key:value` lines. Unknown keys and order survive a rewrite, because the
/// official game owns this file too.
#[derive(Default)]
pub struct Options(Vec<(String, String)>);

impl Options {
    pub fn parse(text: &str) -> Self {
        Self(text.lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.into(), v.trim_end().into())).collect())
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    pub fn set(&mut self, key: &str, value: &str) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some((_, v)) => *v = value.into(),
            None => self.0.push((key.into(), value.into())),
        }
    }
    pub fn to_text(&self) -> String {
        self.0.iter().map(|(k, v)| format!("{k}:{v}\n")).collect()
    }
}

/// One line of `external_servers.txt`: `index:name:host:port:timestamp`.
#[derive(Clone, Debug, PartialEq)]
pub struct ExternalServer {
    pub name: String,
    pub host: String,
    pub port: u16,
}

pub fn load_servers(paths: &Paths) -> Vec<ExternalServer> {
    std::fs::read_to_string(paths.external_servers()).map(|t| parse_servers(&t)).unwrap_or_default()
}

fn parse_servers(text: &str) -> Vec<ExternalServer> {
    text.lines()
        .filter_map(|line| {
            let (_, rest) = line.split_once(':')?;
            // Timestamp is optional; names may not contain ':' in the official format.
            let mut parts = rest.split(':');
            let name = parts.next()?.to_string();
            let host = parts.next()?.to_string();
            let port = parts.next()?.trim().parse().ok()?;
            Some(ExternalServer { name, host, port })
        })
        .collect()
}

pub fn save_servers(paths: &Paths, servers: &[ExternalServer]) -> std::io::Result<()> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let text: String = servers
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{}:{}:{}:{}:{now}\n", i + 1, s.name.replace(':', " "), s.host, s.port))
        .collect();
    write_atomic(&paths.external_servers(), text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_keep_unknown_keys() {
        let mut o = Options::parse("a:1\ngfx_vsync:1\nz:x:y\n");
        o.set("gfx_vsync", "0");
        assert_eq!(o.to_text(), "a:1\ngfx_vsync:0\nz:x:y\n");
    }

    #[test]
    fn config_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::resolve(Some(dir.path())).unwrap();
        let cfg = Config { username: "Ada".into(), lod_distance: 9999, ..Config::default() };
        cfg.save(&paths).unwrap();
        let back = Config::load(&paths);
        assert_eq!(back.username, "Ada");
        assert_eq!(back.lod_distance, MAX_LOD_DISTANCE);
        assert_eq!(back.device_id, cfg.device_id);
    }

    #[test]
    fn servers_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::resolve(Some(dir.path())).unwrap();
        let list = vec![ExternalServer { name: "Home".into(), host: "10.0.0.2".into(), port: 19132 }];
        save_servers(&paths, &list).unwrap();
        assert_eq!(load_servers(&paths), list);
    }
}
