//! Loads `.wasm` and `.rbmod` mods from `mods/`.
//!
//! An `.rbmod` is a zip with `fabric.mod.json` and a WebAssembly entrypoint. Mods run in `wasmi`
//! with no file, network or process access, bounded memory, and a fuel budget per call, so a
//! broken mod is disabled instead of hanging the client.
//!
//! Guest exports: `memory`, `rb_alloc(len) -> ptr`, `on_initialize_client()` and
//! `on_event(hook, ptr, len) -> i32` (non-zero cancels a cancellable hook).
//! Host imports (module `rustbedrock`): `log`, `chat`, `draw_text`, `draw_rect`, `draw_box`,
//! `player_pos`, `config_number`, `config_text`.

use super::events::{Hook, Payload};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use wasmi::{Caller, Engine, Instance, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc};

const FUEL_PER_CALL: u64 = 20_000_000;
const MAX_MEMORY: usize = 64 << 20;
const MAX_WASM: u64 = 64 << 20;
const MAX_DRAWS: usize = 4096;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Manifest {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    pub name: String,
    pub description: String,
    pub authors: Vec<Value>,
    pub icon: Option<String>,
    pub entrypoints: Entrypoints,
    pub depends: BTreeMap<String, Value>,
    pub custom: Value,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Entrypoints {
    pub client: Vec<Value>,
}

impl Manifest {
    pub fn author_names(&self) -> String {
        let name = |a: &Value| a.as_str().or_else(|| a.get("name")?.as_str()).unwrap_or("?").to_string();
        self.authors.iter().map(name).collect::<Vec<_>>().join(", ")
    }
}

/// One generated config widget, declared under `custom.modmenu.config`.
#[derive(Clone, Debug, PartialEq)]
pub enum OptionKind {
    Toggle,
    Slider { min: f64, max: f64 },
    Text,
    Choice(Vec<String>),
}
#[derive(Clone, Debug)]
pub struct ConfigOption {
    pub key: String,
    pub label: String,
    pub kind: OptionKind,
}

fn parse_options(custom: &Value) -> (Vec<ConfigOption>, BTreeMap<String, Value>) {
    let mut values = BTreeMap::new();
    let mut out = Vec::new();
    for o in custom.pointer("/modmenu/config").and_then(Value::as_array).into_iter().flatten() {
        let Some(key) = o.get("key").and_then(Value::as_str) else { continue };
        let num = |k: &str, d: f64| o.get(k).and_then(Value::as_f64).unwrap_or(d);
        let (kind, default) = match o.get("type").and_then(Value::as_str) {
            Some("boolean") => (OptionKind::Toggle, Value::Bool(false)),
            Some("number") => {
                let (min, max) = (num("min", 0.0), num("max", 100.0));
                (OptionKind::Slider { min, max: max.max(min) }, min.into())
            }
            Some("choice") => {
                let c: Vec<String> = o.get("choices").and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
                let first = c.first().cloned().unwrap_or_default();
                (OptionKind::Choice(c), first.into())
            }
            _ => (OptionKind::Text, "".into()),
        };
        values.insert(key.to_string(), o.get("default").cloned().unwrap_or(default));
        let label = o.get("label").and_then(Value::as_str).unwrap_or(key).to_string();
        out.push(ConfigOption { key: key.into(), label, kind });
    }
    (out, values)
}

/// Screen-space or world-space primitives a mod asked for this frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Draw {
    Text { x: f32, y: f32, color: u32, text: String },
    Rect { x: f32, y: f32, w: f32, h: f32, color: u32 },
    Box { min: [f32; 3], max: [f32; 3], color: u32 },
}

struct Host {
    id: String,
    limits: StoreLimits,
    draws: Vec<Draw>,
    chat: Vec<String>,
    player: [f64; 3],
    config: BTreeMap<String, Value>,
}

struct Running {
    store: Store<Host>,
    alloc: Option<TypedFunc<i32, i32>>,
    event: Option<TypedFunc<(i32, i32, i32), i32>>,
    memory: Option<Memory>,
    /// Reused guest buffer: pointer and capacity.
    buffer: (i32, usize),
}

pub struct LoadedMod {
    pub manifest: Manifest,
    pub path: PathBuf,
    pub icon: Option<Vec<u8>>,
    pub options: Vec<ConfigOption>,
    pub config: BTreeMap<String, Value>,
    pub enabled: bool,
    pub error: Option<String>,
    running: Option<Running>,
}

fn guest_str(caller: &Caller<'_, Host>, ptr: i32, len: i32) -> Option<String> {
    let mem = caller.get_export("memory")?.into_memory()?;
    let (start, len) = (ptr as u32 as usize, len as u32 as usize);
    let bytes = mem.data(caller).get(start..start.checked_add(len)?)?;
    Some(String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).into_owned())
}

fn guest_write(caller: &mut Caller<'_, Host>, ptr: i32, data: &[u8]) -> bool {
    let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) else { return false };
    mem.write(caller, ptr as u32 as usize, data).is_ok()
}

fn linker(engine: &Engine) -> Result<Linker<Host>> {
    const M: &str = "rustbedrock";
    let mut l = Linker::<Host>::new(engine);
    l.func_wrap(M, "log", |c: Caller<'_, Host>, p: i32, n: i32| {
        if let Some(s) = guest_str(&c, p, n) {
            log::info!("[{}] {s}", c.data().id);
        }
    })?;
    l.func_wrap(M, "chat", |mut c: Caller<'_, Host>, p: i32, n: i32| {
        if let Some(s) = guest_str(&c, p, n)
            && c.data().chat.len() < 32
        {
            c.data_mut().chat.push(s);
        }
    })?;
    let push = |c: &mut Caller<'_, Host>, d: Draw| {
        if c.data().draws.len() < MAX_DRAWS {
            c.data_mut().draws.push(d);
        }
    };
    l.func_wrap(M, "draw_text", move |mut c: Caller<'_, Host>, x: f32, y: f32, color: i32, p: i32, n: i32| {
        if let Some(text) = guest_str(&c, p, n) {
            push(&mut c, Draw::Text { x, y, color: color as u32, text });
        }
    })?;
    l.func_wrap(M, "draw_rect", move |mut c: Caller<'_, Host>, x: f32, y: f32, w: f32, h: f32, color: i32| {
        push(&mut c, Draw::Rect { x, y, w, h, color: color as u32 });
    })?;
    l.func_wrap(M, "draw_box", move |mut c: Caller<'_, Host>, x0: f32, y0: f32, z0: f32, x1: f32, y1: f32, z1: f32, color: i32| {
        push(&mut c, Draw::Box { min: [x0, y0, z0], max: [x1, y1, z1], color: color as u32 });
    })?;
    // Writes three f64 values.
    l.func_wrap(M, "player_pos", |mut c: Caller<'_, Host>, p: i32| -> i32 {
        let bytes: Vec<u8> = c.data().player.iter().flat_map(|v| v.to_le_bytes()).collect();
        i32::from(guest_write(&mut c, p, &bytes))
    })?;
    // Booleans read as 0 or 1, choices as their text length is not needed: use `config_text`.
    l.func_wrap(M, "config_number", |c: Caller<'_, Host>, p: i32, n: i32| -> f64 {
        guest_str(&c, p, n)
            .and_then(|k| c.data().config.get(&k).map(|v| v.as_f64().unwrap_or(f64::from(u8::from(v.as_bool() == Some(true))))))
            .unwrap_or(0.0)
    })?;
    // Copies at most `cap` bytes and returns the full length.
    l.func_wrap(M, "config_text", |mut c: Caller<'_, Host>, p: i32, n: i32, out: i32, cap: i32| -> i32 {
        let Some(s) = guest_str(&c, p, n).and_then(|k| c.data().config.get(&k).and_then(|v| v.as_str().map(str::to_string))) else { return 0 };
        let n = s.len().min(cap.max(0) as usize);
        guest_write(&mut c, out, &s.as_bytes()[..n]);
        s.len() as i32
    })?;
    Ok(l)
}

impl LoadedMod {
    fn read(path: &Path) -> Result<(Self, Vec<u8>)> {
        let file = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let bytes = std::fs::read(path)?;
        let (manifest, wasm, icon) = if bytes.starts_with(b"\0asm") {
            (Manifest { schema_version: 1, id: file.clone(), name: file, version: "0".into(), ..Manifest::default() }, bytes, None)
        } else {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).context("neither a .wasm module nor a zip")?;
            let mut read = |n: &str| -> Result<Vec<u8>> {
                let mut out = Vec::new();
                z.by_name(n).with_context(|| format!("{n} is missing"))?.take(MAX_WASM).read_to_end(&mut out)?;
                Ok(out)
            };
            let m: Manifest = serde_json::from_slice(&read("fabric.mod.json")?).context("fabric.mod.json")?;
            let entry = m
                .entrypoints
                .client
                .first()
                .and_then(|e| e.as_str().or_else(|| e.get("value")?.as_str()))
                .context("fabric.mod.json has no entrypoints.client")?
                .to_string();
            ensure!(entry.ends_with(".wasm"), "entrypoint {entry} is not WebAssembly; Java mods cannot run here");
            let wasm = read(&entry)?;
            let icon = m.icon.as_ref().and_then(|i| read(i).ok());
            (m, wasm, icon)
        };
        ensure!(manifest.schema_version == 1, "unsupported schemaVersion {}", manifest.schema_version);
        ensure!(
            !manifest.id.is_empty() && manifest.id.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)),
            "invalid mod id {:?}",
            manifest.id
        );
        let (options, config) = parse_options(&manifest.custom);
        Ok((Self { manifest, path: path.into(), icon, options, config, enabled: true, error: None, running: None }, wasm))
    }

    fn start(&mut self, engine: &Engine, linker: &Linker<Host>, wasm: &[u8]) -> Result<()> {
        let module = Module::new(engine, wasm).map_err(|e| anyhow::anyhow!("invalid module: {e}"))?;
        let host = Host {
            id: self.manifest.id.clone(),
            limits: StoreLimitsBuilder::new().memory_size(MAX_MEMORY).build(),
            draws: vec![],
            chat: vec![],
            player: [0.0; 3],
            config: self.config.clone(),
        };
        let mut store = Store::new(engine, host);
        store.limiter(|h| &mut h.limits);
        store.set_fuel(FUEL_PER_CALL).map_err(|e| anyhow::anyhow!("{e}"))?;
        let instance: Instance = linker.instantiate_and_start(&mut store, &module).map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut r = Running {
            alloc: instance.get_typed_func(&store, "rb_alloc").ok(),
            event: instance.get_typed_func(&store, "on_event").ok(),
            memory: instance.get_memory(&store, "memory"),
            buffer: (0, 0),
            store,
        };
        if let Ok(init) = instance.get_typed_func::<(), ()>(&r.store, "on_initialize_client") {
            init.call(&mut r.store, ()).map_err(|e| anyhow::anyhow!("onInitializeClient: {e}"))?;
        }
        self.running = Some(r);
        Ok(())
    }
}

impl Running {
    fn call(&mut self, hook: Hook, json: &[u8]) -> Result<bool> {
        let Some(event) = self.event else { return Ok(false) };
        let e = |e: wasmi::Error| anyhow::anyhow!("{e}");
        self.store.set_fuel(FUEL_PER_CALL).map_err(e)?;
        let mut ptr = 0;
        let mut len = 0;
        if let (Some(alloc), Some(mem)) = (self.alloc, self.memory) {
            if self.buffer.1 < json.len() {
                let cap = json.len().next_power_of_two().max(256);
                self.buffer = (alloc.call(&mut self.store, cap as i32).map_err(e)?, cap);
            }
            ptr = self.buffer.0;
            len = json.len() as i32;
            if mem.write(&mut self.store, ptr as u32 as usize, json).is_err() {
                bail!("rb_alloc returned an out-of-bounds buffer");
            }
        }
        Ok(event.call(&mut self.store, (hook as i32, ptr, len)).map_err(e)? != 0 && hook.cancellable())
    }
}

#[derive(Default)]
pub struct ModLoader {
    pub mods: Vec<LoadedMod>,
}

impl ModLoader {
    pub fn load_dir(dir: &Path, saved: &HashMap<String, BTreeMap<String, Value>>) -> Self {
        let mut config = wasmi::Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let linker = match linker(&engine) {
            Ok(l) => l,
            Err(e) => {
                log::error!("mod host: {e:#}");
                return Self::default();
            }
        };
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| ["wasm", "rbmod", "zip"].iter().any(|x| e.eq_ignore_ascii_case(x))))
            .collect();
        files.sort();
        let mut read: Vec<(LoadedMod, Vec<u8>)> = Vec::new();
        for f in files {
            match LoadedMod::read(&f) {
                Ok((m, _)) if read.iter().any(|(o, _)| o.manifest.id == m.manifest.id) => log::warn!("duplicate mod id {}; skipping {}", m.manifest.id, f.display()),
                Ok(m) => read.push(m),
                Err(e) => {
                    log::warn!("mod {}: {e:#}", f.display());
                    let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let manifest = Manifest { id: name.clone(), name, ..Manifest::default() };
                    let broken = LoadedMod { manifest, path: f, icon: None, options: vec![], config: BTreeMap::new(), enabled: false, error: Some(format!("{e:#}")), running: None };
                    read.push((broken, vec![]));
                }
            }
        }
        let ids: HashSet<String> = read.iter().filter(|(m, _)| m.error.is_none()).map(|(m, _)| m.manifest.id.clone()).collect();
        let provided = ["rustbedrock", "fabricloader", "fabric-api", "fabric", "minecraft", "java"];
        let mut mods = Vec::new();
        for (mut m, wasm) in read {
            if let Some(values) = saved.get(&m.manifest.id) {
                for (k, v) in values {
                    if let Some(slot) = m.config.get_mut(k) {
                        *slot = v.clone();
                    }
                }
            }
            if m.error.is_none() {
                let missing = m.manifest.depends.keys().find(|d| !provided.contains(&d.as_str()) && !ids.contains(*d));
                let r = match missing {
                    Some(d) => Err(anyhow::anyhow!("needs the mod {d}, which is not installed")),
                    None => m.start(&engine, &linker, &wasm),
                };
                if let Err(e) = r {
                    log::warn!("mod {}: {e:#}", m.manifest.id);
                    m.error = Some(format!("{e:#}"));
                    m.enabled = false;
                }
            }
            mods.push(m);
        }
        Self { mods }
    }

    /// Sends a hook to every enabled mod. Returns true if one cancelled it.
    pub fn dispatch(&mut self, hook: Hook, payload: &Payload<'_>) -> bool {
        if self.mods.is_empty() {
            return false;
        }
        let json = serde_json::to_vec(payload).unwrap_or_default();
        let mut cancelled = false;
        for m in self.mods.iter_mut().filter(|m| m.enabled) {
            let Some(r) = &mut m.running else { continue };
            match r.call(hook, &json) {
                Ok(c) => cancelled |= c,
                Err(e) => {
                    log::error!("mod {} disabled: {e:#}", m.manifest.id);
                    m.error = Some(format!("{e:#}"));
                    m.enabled = false;
                }
            }
        }
        cancelled
    }

    pub fn set_player(&mut self, pos: [f64; 3]) {
        for r in self.mods.iter_mut().filter_map(|m| m.running.as_mut()) {
            r.store.data_mut().player = pos;
        }
    }
    pub fn take_draws(&mut self) -> Vec<Draw> {
        self.mods.iter_mut().filter_map(|m| m.running.as_mut()).flat_map(|r| std::mem::take(&mut r.store.data_mut().draws)).collect()
    }
    pub fn take_chat(&mut self) -> Vec<String> {
        self.mods.iter_mut().filter_map(|m| m.running.as_mut()).flat_map(|r| std::mem::take(&mut r.store.data_mut().chat)).collect()
    }
    pub fn set_config(&mut self, id: &str, key: &str, value: Value) {
        if let Some(m) = self.mods.iter_mut().find(|m| m.manifest.id == id) {
            m.config.insert(key.into(), value.clone());
            if let Some(r) = &mut m.running {
                r.store.data_mut().config.insert(key.into(), value);
            }
        }
    }
    pub fn saved_config(&self) -> HashMap<String, BTreeMap<String, Value>> {
        self.mods.iter().filter(|m| !m.config.is_empty()).map(|m| (m.manifest.id.clone(), m.config.clone())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packs::tests::zip_with;

    const WAT: &str = r#"(module
        (import "rustbedrock" "chat" (func $chat (param i32 i32)))
        (import "rustbedrock" "draw_rect" (func $rect (param f32 f32 f32 f32 i32)))
        (import "rustbedrock" "config_number" (func $num (param i32 i32) (result f64)))
        (memory (export "memory") 1)
        (data (i32.const 0) "hello")
        (data (i32.const 16) "size")
        (func (export "rb_alloc") (param i32) (result i32) (i32.const 1024))
        (func (export "on_initialize_client") (call $chat (i32.const 0) (i32.const 5)))
        (func (export "on_event") (param $k i32) (param i32 i32) (result i32)
          (if (i32.eq (local.get $k) (i32.const 4))
            (then (call $rect (f32.const 1) (f32.const 2) (f32.demote_f64 (call $num (i32.const 16) (i32.const 4))) (f32.const 4) (i32.const -1))))
          (if (i32.eq (local.get $k) (i32.const 1)) (then (loop $l (br $l))))
          (i32.const 1)))"#;

    fn install(dir: &Path) {
        let wasm = wat::parse_str(WAT).unwrap();
        let manifest = br#"{"schemaVersion":1,"id":"demo","version":"1.0","name":"Demo","authors":["Ada",{"name":"Bob"}],
            "entrypoints":{"client":["demo.wasm"]},"depends":{"minecraft":"*"},
            "custom":{"modmenu":{"config":[{"key":"size","type":"number","min":1,"max":50,"default":12}]}}}"#;
        std::fs::write(dir.join("demo.rbmod"), zip_with(&[("fabric.mod.json", manifest), ("demo.wasm", &wasm)])).unwrap();
    }

    #[test]
    fn lifecycle_hooks_and_config() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path());
        let saved = HashMap::from([("demo".to_string(), BTreeMap::from([("size".to_string(), Value::from(33.0))]))]);
        let mut l = ModLoader::load_dir(dir.path(), &saved);
        assert_eq!(l.mods[0].error, None);
        assert_eq!(l.mods[0].manifest.author_names(), "Ada, Bob");
        assert_eq!(l.take_chat(), vec!["hello"]);
        assert!(!l.dispatch(Hook::HudRender, &Payload::default())); // not cancellable
        assert_eq!(l.take_draws(), vec![Draw::Rect { x: 1.0, y: 2.0, w: 33.0, h: 4.0, color: u32::MAX }]);
        assert!(l.dispatch(Hook::Chat, &Payload { message: Some("hi"), ..Payload::default() }));
    }

    #[test]
    fn runaway_mod_is_disabled() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path());
        let mut l = ModLoader::load_dir(dir.path(), &HashMap::new());
        l.dispatch(Hook::EndClientTick, &Payload::default()); // infinite loop
        assert!(!l.mods[0].enabled && l.mods[0].error.is_some());
        assert!(!l.dispatch(Hook::Chat, &Payload::default()));
    }

    #[test]
    fn broken_mods_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("x.wasm"), b"\0asmjunk").unwrap();
        std::fs::write(dir.path().join("y.rbmod"), zip_with(&[("fabric.mod.json", br#"{"schemaVersion":1,"id":"y","entrypoints":{"client":["a.b.Main"]}}"#)])).unwrap();
        let l = ModLoader::load_dir(dir.path(), &HashMap::new());
        assert_eq!(l.mods.iter().filter(|m| m.error.is_some()).count(), 2);
    }
}
