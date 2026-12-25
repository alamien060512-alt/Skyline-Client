//! Installs anything a user drops on the window, picks, downloads or copies into a watched folder.

use super::{PackKind, inspect};
use crate::storage::paths::{Paths, safe_join, sanitize};
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Refuse archives that expand beyond this.
const MAX_UNPACKED: u64 = 16 << 30;

#[derive(Debug, PartialEq)]
pub enum Installed {
    ResourcePack(String),
    BehaviorPack(String),
    World(PathBuf),
    Schematic(PathBuf),
    Replay(PathBuf),
    Shader(String),
    Mod(PathBuf),
    Skin(String),
    Profile(PathBuf),
}

impl Installed {
    pub fn message(&self) -> String {
        let f = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match self {
            Self::ResourcePack(n) => format!("Installed resource pack {n}"),
            Self::BehaviorPack(n) => format!("Installed behavior pack {n}"),
            Self::World(p) => format!("Imported world {}", f(p)),
            Self::Schematic(p) => format!("Imported schematic {}", f(p)),
            Self::Replay(p) => format!("Imported replay {}", f(p)),
            Self::Shader(n) => format!("Installed shader pack {n}"),
            Self::Mod(p) => format!("Installed mod {}; restart to load it", f(p)),
            Self::Skin(n) => format!("Added skin {n}"),
            Self::Profile(p) => format!("Imported profile {}", f(p)),
        }
    }
}

fn unique(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (0..).map(|i| if i == 0 { dir.join(name) } else { dir.join(format!("{stem} ({i}){ext}")) }).find(|p| !p.exists()).expect("unbounded")
}

fn copy_into(paths: &Paths, dir: &str, file: &Path) -> Result<PathBuf> {
    let name = sanitize(&file.file_name().unwrap_or_default().to_string_lossy());
    let dest = paths.dir(dir).join(&name);
    if file.canonicalize().ok() == dest.canonicalize().ok() && dest.exists() {
        return Ok(dest); // already in place
    }
    let dest = unique(&paths.dir(dir), &name);
    std::fs::copy(file, &dest).with_context(|| format!("copying to {}", dest.display()))?;
    Ok(dest)
}

/// Extracts an archive, rejecting path escapes and oversized content.
pub fn extract(file: &Path, dest: &Path) -> Result<()> {
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(file)?)).context("not a zip archive")?;
    let mut budget = MAX_UNPACKED;
    for i in 0..z.len() {
        let e = z.by_index(i)?;
        let name = e.name()?.to_string();
        let Some(out) = safe_join(dest, &name) else {
            if name.trim_matches(['/', '\\', '.']).is_empty() {
                continue;
            }
            bail!("archive contains the unsafe path {name}");
        };
        if e.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut f = std::fs::File::create(&out)?;
        let n = std::io::copy(&mut e.take(budget + 1), &mut f)?;
        ensure!(n <= budget, "archive expands to more than {} GiB", MAX_UNPACKED >> 30);
        budget -= n;
    }
    Ok(())
}

fn install_pack(paths: &Paths, file: &Path) -> Result<Installed> {
    let info = inspect(file)?;
    let dir = match info.kind {
        PackKind::Bedrock => "resource_packs",
        PackKind::Java => "java_resource_packs",
        PackKind::Behavior => "behavior_packs",
    };
    if info.kind == PackKind::Java {
        copy_into(paths, dir, file)?;
        return Ok(Installed::ResourcePack(info.name));
    }
    // Bedrock packs are unpacked so the official game can use them too.
    let dest = unique(&paths.dir(dir), &sanitize(&info.name));
    let tmp = dest.with_extension("installing");
    let _ = std::fs::remove_dir_all(&tmp);
    if let Err(e) = extract(file, &tmp) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    let root = if tmp.join("manifest.json").is_file() {
        tmp.clone()
    } else {
        std::fs::read_dir(&tmp)?.flatten().map(|e| e.path()).find(|p| p.join("manifest.json").is_file()).context("manifest.json")?
    };
    std::fs::rename(&root, &dest)?;
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(if info.kind == PackKind::Behavior { Installed::BehaviorPack(info.name) } else { Installed::ResourcePack(info.name) })
}

fn names(file: &Path) -> Result<Vec<String>> {
    let z = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(file)?)).context("not a zip archive")?;
    Ok(z.file_names().filter_map(|n| Some(n.ok()?.replace('\\', "/"))).collect())
}

/// Installs one file, deciding by extension and, for `.zip`, by content.
pub fn install(paths: &Paths, file: &Path) -> Result<Vec<Installed>> {
    ensure!(file.is_file(), "{} is not a file", file.display());
    let ext = file.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let one = |i: Installed| Ok(vec![i]);
    match ext.as_str() {
        "mcpack" => one(install_pack(paths, file)?),
        "mcaddon" => {
            let tmp = paths.dir("exports").join(format!(".addon_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&tmp);
            let run = || -> Result<Vec<Installed>> {
                extract(file, &tmp)?;
                let mut out = Vec::new();
                for e in std::fs::read_dir(&tmp)?.flatten() {
                    let p = e.path();
                    if p.extension().is_some_and(|x| x == "mcpack" || x == "zip") {
                        out.push(install_pack(paths, &p)?);
                    } else if p.join("manifest.json").is_file() {
                        let info = inspect(&p)?;
                        let behavior = info.kind == PackKind::Behavior;
                        let dest = unique(&paths.dir(if behavior { "behavior_packs" } else { "resource_packs" }), &sanitize(&info.name));
                        std::fs::rename(&p, dest)?;
                        out.push(if behavior { Installed::BehaviorPack(info.name) } else { Installed::ResourcePack(info.name) });
                    }
                }
                ensure!(!out.is_empty(), "the add-on contains no packs");
                Ok(out)
            };
            let r = run();
            let _ = std::fs::remove_dir_all(&tmp);
            r
        }
        "mcworld" => {
            let dest = unique(&paths.worlds(), &sanitize(&file.file_stem().unwrap_or_default().to_string_lossy()));
            if let Err(e) = extract(file, &dest).and_then(|()| crate::world::leveldb::world_info(&dest).map(drop)) {
                let _ = std::fs::remove_dir_all(&dest);
                return Err(e.context("not a valid .mcworld"));
            }
            one(Installed::World(dest))
        }
        "litematic" | "schem" => {
            crate::schematics::Schematic::load(file)?;
            one(Installed::Schematic(copy_into(paths, "schematics", file)?))
        }
        "mcreplay" => {
            crate::replay::recorder::read_header(file)?;
            one(Installed::Replay(copy_into(paths, "replays", file)?))
        }
        "wasm" | "rbmod" => one(Installed::Mod(copy_into(paths, "mods", file)?)),
        "rbprofile" => one(Installed::Profile(crate::exporter::import_profile(paths, file)?)),
        "png" => {
            let name = sanitize(&file.file_name().unwrap_or_default().to_string_lossy());
            crate::wardrobe::load_skin(file)?;
            copy_into(paths, "skins", file)?;
            one(Installed::Skin(name))
        }
        "zip" => {
            let names = names(file)?;
            let any = |f: &dyn Fn(&str) -> bool| names.iter().any(|n| f(n));
            if any(&|n| n.ends_with("fabric.mod.json")) {
                one(Installed::Mod(copy_into(paths, "mods", file)?))
            } else if any(&|n| n.starts_with("shaders/") || n.contains("/shaders/") && (n.ends_with(".fsh") || n.ends_with(".vsh"))) {
                let p = copy_into(paths, "shaderpacks", file)?;
                one(Installed::Shader(p.file_name().unwrap_or_default().to_string_lossy().into_owned()))
            } else if any(&|n| n.ends_with("level.dat")) {
                let world = paths.dir("exports").join("import.mcworld");
                std::fs::copy(file, &world)?;
                let r = install(paths, &world);
                let _ = std::fs::remove_file(world);
                r
            } else if any(&|n| n.ends_with("profile.json")) {
                one(Installed::Profile(crate::exporter::import_profile(paths, file)?))
            } else {
                one(install_pack(paths, file)?)
            }
        }
        _ => bail!("RustBedrock does not know how to open .{ext} files"),
    }
}

/// Polls the pack folders so files copied in by hand show up without a restart.
pub struct Watcher {
    seen: BTreeMap<PathBuf, SystemTime>,
    next: Instant,
}

const WATCHED: [&str; 4] = ["resource_packs", "java_resource_packs", "behavior_packs", "shaderpacks"];

impl Watcher {
    pub fn new(paths: &Paths) -> Self {
        Self { seen: Self::scan(paths), next: Instant::now() + Duration::from_secs(2) }
    }
    fn scan(paths: &Paths) -> BTreeMap<PathBuf, SystemTime> {
        WATCHED
            .iter()
            .flat_map(|d| paths.shared_dirs(d))
            .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
            .filter_map(|e| Some((e.path(), e.metadata().ok()?.modified().ok()?)))
            .collect()
    }
    /// True when something changed since the last call; checks at most every two seconds.
    pub fn changed(&mut self, paths: &Paths) -> bool {
        if Instant::now() < self.next {
            return false;
        }
        self.next = Instant::now() + Duration::from_secs(2);
        let now = Self::scan(paths);
        let changed = now != self.seen;
        self.seen = now;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packs::tests::{png, zip_with};

    #[test]
    fn installs_by_content() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::resolve(Some(&dir.path().join("root"))).unwrap();
        let put = |n: &str, b: Vec<u8>| {
            let p = dir.path().join(n);
            std::fs::write(&p, b).unwrap();
            p
        };
        let manifest: &[u8] = br#"{"header":{"name":"P","uuid":"x"},"modules":[{"type":"resources"}]}"#;
        let r = install(&paths, &put("a.mcpack", zip_with(&[("manifest.json", manifest)]))).unwrap();
        assert_eq!(r, vec![Installed::ResourcePack("P".into())]);
        assert!(paths.dir("resource_packs/P/manifest.json").is_file());
        let r = install(&paths, &put("s.zip", zip_with(&[("shaders/final.fsh", b"x")]))).unwrap();
        assert_eq!(r, vec![Installed::Shader("s.zip".into())]);
        assert!(install(&paths, &put("evil.mcpack", zip_with(&[("manifest.json", manifest), ("../../evil", b"x")]))).is_err());
        assert!(!dir.path().join("evil").exists());
        assert!(matches!(install(&paths, &put("skin.png", png(64, [1, 1, 1, 255]))).unwrap()[0], Installed::Skin(_)));
        assert!(install(&paths, &put("bad.png", png(33, [1, 1, 1, 255]))).is_err());
        assert!(install(&paths, &put("x.exe", vec![1])).is_err());
    }
}
