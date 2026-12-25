//! Bedrock (`manifest.json`) and Java (`pack.mcmeta`) resource packs, plus behaviour packs.
pub mod installer;
pub mod modrinth;

use crate::assets::downloader;
use crate::assets::terrain::parse_jsonc;
use crate::config::Config;
use crate::storage::paths::{Paths, write_atomic};
use anyhow::{Context, Result};
use image::RgbaImage;
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackKind {
    Bedrock,
    Java,
    Behavior,
}

#[derive(Clone, Debug)]
pub struct PackInfo {
    pub path: PathBuf,
    /// File or folder name; the identity used in the config.
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: PackKind,
    pub uuid: Option<String>,
    pub version: Vec<i64>,
    pub icon: Option<Vec<u8>>,
}

/// Largest single file we decompress from a pack.
const MAX_ENTRY: u64 = 128 << 20;

type Zip = zip::ZipArchive<BufReader<std::fs::File>>;

enum Source {
    Dir(PathBuf),
    Zip { archive: Mutex<Zip>, names: HashMap<String, usize>, prefix: String },
}

impl Source {
    /// Opens a folder or archive, descending into a single wrapper folder if there is one.
    fn open(path: &Path) -> Result<Self> {
        const ROOTS: [&str; 2] = ["manifest.json", "pack.mcmeta"];
        if path.is_dir() {
            let has = |d: &Path| ROOTS.iter().any(|r| d.join(r).is_file());
            if has(path) {
                return Ok(Self::Dir(path.into()));
            }
            let inner = std::fs::read_dir(path)?.flatten().map(|e| e.path()).find(|p| p.is_dir() && has(p));
            return Ok(Self::Dir(inner.unwrap_or_else(|| path.into())));
        }
        let mut archive = zip::ZipArchive::new(BufReader::new(std::fs::File::open(path)?)).context("not a zip archive")?;
        let mut names = HashMap::new();
        for i in 0..archive.len() {
            names.insert(archive.by_index_raw(i)?.name()?.replace('\\', "/"), i);
        }
        let prefix = names
            .keys()
            .filter_map(|n| ROOTS.iter().find_map(|r| n.strip_suffix(r)))
            .filter(|p| p.is_empty() || p.ends_with('/'))
            .min_by_key(|p| p.len())
            .unwrap_or_default()
            .to_string();
        Ok(Self::Zip { archive: Mutex::new(archive), names, prefix })
    }

    fn read(&self, rel: &str) -> Option<Vec<u8>> {
        match self {
            Self::Dir(d) => std::fs::read(crate::storage::paths::safe_join(d, rel)?).ok(),
            Self::Zip { archive, names, prefix } => {
                let i = *names.get(&format!("{prefix}{rel}"))?;
                let mut a = archive.lock();
                let e = a.by_index(i).ok()?;
                let mut out = Vec::new();
                e.take(MAX_ENTRY).read_to_end(&mut out).ok()?;
                Some(out)
            }
        }
    }
}

struct Loaded {
    source: Source,
    kind: PackKind,
}

/// Active packs, highest priority first, with vanilla last.
#[derive(Default)]
pub struct PackStack {
    packs: Vec<Loaded>,
}

impl PackStack {
    pub fn load(paths: &Paths, config: &Config) -> Self {
        let installed = list(paths);
        let mut packs = Vec::new();
        for id in &config.resource_packs {
            let Some(info) = installed.iter().find(|p| p.id == *id) else {
                log::warn!("resource pack {id} is no longer installed");
                continue;
            };
            match Source::open(&info.path) {
                Ok(source) => packs.push(Loaded { source, kind: info.kind }),
                Err(e) => log::warn!("resource pack {id}: {e:#}"),
            }
        }
        let vanilla = downloader::cache_dir(paths).join("resource_pack");
        if vanilla.is_dir() {
            packs.push(Loaded { source: Source::Dir(vanilla), kind: PackKind::Bedrock });
        }
        Self { packs }
    }

    /// Adds in-memory server packs above everything else.
    pub fn push_server_pack(&mut self, path: &Path) -> Result<()> {
        self.packs.insert(0, Loaded { source: Source::open(path)?, kind: PackKind::Bedrock });
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.packs.is_empty()
    }

    pub fn read(&self, rel: &str) -> Option<Vec<u8>> {
        self.packs.iter().find_map(|p| p.source.read(rel))
    }
    pub fn read_all(&self, rel: &str) -> Vec<Vec<u8>> {
        self.packs.iter().filter_map(|p| p.source.read(rel)).collect()
    }

    pub fn image(&self, rel_no_ext: &str) -> Option<RgbaImage> {
        self.packs.iter().find_map(|p| decode(&p.source, rel_no_ext))
    }

    /// Looks a block texture up per pack in that pack's own naming. The flag is true for Java art.
    pub fn block_texture(&self, bedrock: Option<&str>, java: &[String]) -> Option<(RgbaImage, bool)> {
        self.packs.iter().find_map(|p| match p.kind {
            PackKind::Java => java.iter().find_map(|n| decode(&p.source, &format!("assets/minecraft/textures/block/{n}"))).map(|i| (i, true)),
            _ => decode(&p.source, bedrock?).map(|i| (i, false)),
        })
    }

    /// Native resolution, judged by a few textures nearly every pack replaces.
    pub fn block_resolution(&self) -> u32 {
        let probes = [("textures/blocks/stone", "stone"), ("textures/blocks/dirt", "dirt"), ("textures/blocks/planks_oak", "oak_planks")];
        probes.iter().filter_map(|(b, j)| self.block_texture(Some(b), &[j.to_string()])).map(|(i, _)| i.width().next_power_of_two()).max().unwrap_or(16)
    }
}

fn decode(source: &Source, rel: &str) -> Option<RgbaImage> {
    use image::ImageFormat;
    [("png", ImageFormat::Png), ("tga", ImageFormat::Tga), ("jpg", ImageFormat::Jpeg)].into_iter().find_map(|(ext, f)| {
        let bytes = source.read(&format!("{rel}.{ext}"))?;
        image::load_from_memory_with_format(&bytes, f).map_err(|e| log::warn!("{rel}.{ext}: {e}")).ok().map(|i| i.to_rgba8())
    })
}

/// Reads a pack's identity from a folder or archive.
pub fn inspect(path: &Path) -> Result<PackInfo> {
    let source = Source::open(path)?;
    let id = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if let Some(m) = source.read("manifest.json") {
        let v = parse_jsonc(&m).context("manifest.json")?;
        let header = v.get("header").context("manifest.json has no header")?;
        let text = |k: &str| header.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let behavior = v
            .get("modules")
            .and_then(Value::as_array)
            .is_some_and(|m| m.iter().any(|m| matches!(m.get("type").and_then(Value::as_str), Some("data" | "script" | "javascript"))));
        let version = match header.get("version") {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_i64).collect(),
            Some(Value::String(s)) => s.split(['.', '-']).filter_map(|p| p.parse().ok()).take(3).collect(),
            _ => vec![1, 0, 0],
        };
        let mut name = crate::util::strip_format(&text("name"));
        if name.is_empty() || name == "pack.name" {
            name.clone_from(&id);
        }
        return Ok(PackInfo {
            path: path.into(),
            id,
            name,
            description: crate::util::strip_format(&text("description")),
            kind: if behavior { PackKind::Behavior } else { PackKind::Bedrock },
            uuid: Some(text("uuid")).filter(|u| !u.is_empty()),
            version,
            icon: source.read("pack_icon.png"),
        });
    }
    let meta = source.read("pack.mcmeta").context("neither manifest.json nor pack.mcmeta was found")?;
    let v = parse_jsonc(&meta).context("pack.mcmeta")?;
    let d = v.pointer("/pack/description").cloned().unwrap_or_default();
    let description = d.as_str().map(str::to_string).or_else(|| d.get("text").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
    Ok(PackInfo {
        path: path.into(),
        name: id.trim_end_matches(".zip").to_string(),
        id,
        description: crate::util::strip_format(&description),
        kind: PackKind::Java,
        uuid: None,
        version: vec![],
        icon: source.read("pack.png"),
    })
}

/// Every installed pack, including ones shared by Flarial.
pub fn list(paths: &Paths) -> Vec<PackInfo> {
    let mut out: Vec<PackInfo> = Vec::new();
    for kind in ["resource_packs", "java_resource_packs", "behavior_packs"] {
        for dir in paths.shared_dirs(kind) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                let archive = p.extension().is_some_and(|x| ["zip", "mcpack"].iter().any(|e| x.eq_ignore_ascii_case(e)));
                if !(p.is_dir() || archive) || out.iter().any(|o| o.path == p) {
                    continue;
                }
                match inspect(&p) {
                    Ok(i) if !out.iter().any(|o| o.id == i.id) => out.push(i),
                    Ok(_) => {}
                    Err(e) => log::debug!("skipping {}: {e:#}", p.display()),
                }
            }
        }
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

/// Mirrors active Bedrock packs into the official game's `global_resource_packs.json`.
pub fn write_global(paths: &Paths, config: &Config) -> Result<()> {
    let installed = list(paths);
    let entries: Vec<Value> = config
        .resource_packs
        .iter()
        .filter_map(|id| installed.iter().find(|p| p.id == *id && p.kind == PackKind::Bedrock))
        .filter_map(|p| Some(serde_json::json!({ "pack_id": p.uuid.as_ref()?, "version": p.version })))
        .collect();
    write_atomic(&paths.global_packs(), &serde_json::to_vec_pretty(&entries)?)?;
    Ok(())
}

/// Adopts packs the official game enabled, on first launch.
pub fn read_global(paths: &Paths) -> Vec<String> {
    let Ok(bytes) = std::fs::read(paths.global_packs()) else { return vec![] };
    let Ok(Value::Array(list_)) = parse_jsonc(&bytes) else { return vec![] };
    let installed = list(paths);
    list_
        .iter()
        .filter_map(|e| e.get("pack_id")?.as_str())
        .filter_map(|u| installed.iter().find(|p| p.uuid.as_deref() == Some(u)).map(|p| p.id.clone()))
        .collect()
}

/// Enables or disables a behaviour pack in one world's `world_behavior_packs.json`.
pub fn toggle_behavior(world: &Path, pack: &PackInfo, on: bool) -> Result<()> {
    let uuid = pack.uuid.as_ref().context("pack has no uuid")?;
    let file = world.join("world_behavior_packs.json");
    let mut entries = behavior_entries(world);
    entries.retain(|e| e.get("pack_id").and_then(Value::as_str) != Some(uuid));
    if on {
        entries.push(serde_json::json!({ "pack_id": uuid, "version": pack.version }));
    }
    write_atomic(&file, &serde_json::to_vec_pretty(&entries)?)?;
    Ok(())
}
pub fn behavior_entries(world: &Path) -> Vec<Value> {
    std::fs::read(world.join("world_behavior_packs.json")).ok().and_then(|b| parse_jsonc(&b).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

pub type SharedStack = Arc<PackStack>;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    pub fn zip_with(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (n, b) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    pub fn png(size: u32, c: [u8; 4]) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        RgbaImage::from_pixel(size, size, image::Rgba(c)).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn stack_resolves_both_formats() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::resolve(Some(dir.path())).unwrap();
        let bedrock = zip_with(&[
            ("wrap/manifest.json", br#"{"header":{"name":"Bed","uuid":"u-1","version":[1,2,3]},"modules":[{"type":"resources"}]}"#),
            ("wrap/textures/blocks/stone.png", &png(32, [1, 2, 3, 255])),
            ("wrap/textures/terrain_texture.json", br#"{"texture_data":{"stone":{"textures":"textures/blocks/stone"}}}"#),
            ("wrap/blocks.json", br#"{"stone":{"textures":"stone"}}"#),
        ]);
        std::fs::write(paths.dir("resource_packs").join("bed.mcpack"), bedrock).unwrap();
        let java = zip_with(&[
            ("pack.mcmeta", br#"{"pack":{"pack_format":34,"description":"J"}}"#),
            ("assets/minecraft/textures/block/dirt.png", &png(16, [9, 9, 9, 255])),
        ]);
        std::fs::write(paths.dir("java_resource_packs").join("j.zip"), java).unwrap();
        let packs = list(&paths);
        assert_eq!(packs.len(), 2);
        assert_eq!(packs.iter().find(|p| p.id == "bed.mcpack").unwrap().version, vec![1, 2, 3]);
        let config = Config { resource_packs: vec!["j.zip".into(), "bed.mcpack".into()], ..Config::default() };
        let stack = PackStack::load(&paths, &config);
        assert_eq!(stack.block_resolution(), 32);
        let ids = {
            let mut r = crate::world::block::registry_mut();
            [r.intern_name("stone"), r.intern_name("dirt")]
        };
        let t = crate::assets::terrain::Terrain::build(&stack, 2048);
        assert_eq!(t.colors[ids[0].0 as usize], [1, 2, 3]);
        assert_eq!(t.colors[ids[1].0 as usize], [9, 9, 9]);
        write_global(&paths, &config).unwrap();
        assert_eq!(read_global(&paths), vec!["bed.mcpack"]);
    }
}
