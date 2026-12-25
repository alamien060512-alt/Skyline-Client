//! One-click exports. Every export lands in `exports/`; desktop also offers a save dialog and
//! Android hands the file to the system document picker.

use crate::config::Config;
use crate::storage::paths::{Paths, sanitize, timestamp};
use anyhow::{Context, Result, ensure};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Zips a folder. `skip` receives forward-slash relative paths.
fn zip_dir(dir: &Path, out: &Path, skip: &dyn Fn(&str) -> bool) -> Result<()> {
    ensure!(dir.is_dir(), "{} does not exist", dir.display());
    let tmp = out.with_extension("part");
    let mut z = zip::ZipWriter::new(std::io::BufWriter::new(std::fs::File::create(&tmp)?));
    let opts = zip::write::SimpleFileOptions::default().large_file(true);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&d)?.collect::<Result<_, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let rel = p.strip_prefix(dir)?.to_string_lossy().replace('\\', "/");
            if skip(&rel) || e.file_type()?.is_symlink() {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else {
                z.start_file(rel, opts)?;
                std::io::copy(&mut std::fs::File::open(&p)?, &mut z)?;
            }
        }
    }
    z.finish()?.flush()?;
    std::fs::rename(&tmp, out)?;
    Ok(())
}

fn target(paths: &Paths, name: &str, ext: &str) -> PathBuf {
    let base = sanitize(name);
    (0..)
        .map(|i| if i == 0 { format!("{base}.{ext}") } else { format!("{base} ({i}).{ext}") })
        .map(|n| paths.dir("exports").join(n))
        .find(|p| !p.exists())
        .expect("unbounded")
}

/// The world must be closed (or flushed) so LevelDB files are consistent.
pub fn export_world(paths: &Paths, world: &Path, name: &str) -> Result<PathBuf> {
    ensure!(world.join("level.dat").is_file(), "not a world folder");
    let out = target(paths, name, "mcworld");
    zip_dir(world, &out, &|r| r == "db/LOCK" || r.ends_with(".tmp"))?;
    Ok(out)
}

pub fn export_pack(paths: &Paths, pack: &crate::packs::PackInfo) -> Result<PathBuf> {
    use crate::packs::PackKind;
    let ext = if pack.kind == PackKind::Java { "zip" } else { "mcpack" };
    let out = target(paths, &pack.name, ext);
    if pack.path.is_dir() {
        zip_dir(&pack.path, &out, &|_| false)?;
    } else {
        std::fs::copy(&pack.path, &out)?;
    }
    Ok(out)
}

/// Bundles several packs into one `.mcaddon`.
pub fn export_addon(paths: &Paths, name: &str, packs: &[crate::packs::PackInfo]) -> Result<PathBuf> {
    ensure!(!packs.is_empty(), "select at least one pack");
    let staging = tempdir(paths, "addon")?;
    let run = || -> Result<PathBuf> {
        for (i, p) in packs.iter().enumerate() {
            ensure!(p.kind != crate::packs::PackKind::Java, "{} is a Java pack and cannot go into an .mcaddon", p.name);
            let file = staging.join(format!("{i}_{}.mcpack", sanitize(&p.name)));
            if p.path.is_dir() {
                zip_dir(&p.path, &file, &|_| false)?;
            } else {
                std::fs::copy(&p.path, file)?;
            }
        }
        let out = target(paths, name, "mcaddon");
        zip_dir(&staging, &out, &|_| false)?;
        Ok(out)
    };
    let r = run();
    let _ = std::fs::remove_dir_all(&staging);
    r
}

fn tempdir(paths: &Paths, tag: &str) -> Result<PathBuf> {
    let d = paths.dir("exports").join(format!(".{tag}_{}_{}", std::process::id(), timestamp()));
    std::fs::create_dir_all(&d)?;
    Ok(d)
}

pub fn export_schematic(paths: &Paths, s: &crate::schematics::Schematic, sponge: bool) -> Result<PathBuf> {
    let out = target(paths, &s.name, if sponge { "schem" } else { "litematic" });
    s.save(&out)?;
    Ok(out)
}

/// Replays and finished videos are copied as they are.
pub fn export_file(paths: &Paths, file: &Path) -> Result<PathBuf> {
    let ext = file.extension().and_then(|e| e.to_str()).context("file has no extension")?;
    let out = target(paths, &file.file_stem().unwrap_or_default().to_string_lossy(), ext);
    std::fs::copy(file, &out)?;
    Ok(out)
}

pub fn save_screenshot(paths: &Paths, width: u32, height: u32, rgba: &[u8]) -> Result<PathBuf> {
    let base = timestamp();
    let dir = paths.dir("screenshots");
    let out = (0..).map(|i| dir.join(if i == 0 { format!("{base}.png") } else { format!("{base}_{i}.png") })).find(|p| !p.exists()).expect("unbounded");
    image::save_buffer(&out, rgba, width, height, image::ColorType::Rgba8)?;
    Ok(out)
}

/// `.rbprofile`: a zip with our `profile.json` plus a flat Flarial-style JSON of the same modules.
pub fn export_profile(paths: &Paths, name: &str, suite: &crate::mods::flarial_suite::Suite, config: &Config) -> Result<PathBuf> {
    let out = target(paths, name, "rbprofile");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&out)?);
    let opts = zip::write::SimpleFileOptions::default();
    z.start_file("profile.json", opts)?;
    // Only settings that describe the look and controls; never accounts, servers or device ids.
    let doc = serde_json::json!({ "format": 1, "name": name, "modules": suite.save(), "keybinds": config.keybinds });
    z.write_all(&serde_json::to_vec_pretty(&doc)?)?;
    z.start_file("flarial.json", opts)?;
    z.write_all(&serde_json::to_vec_pretty(&suite.to_flarial())?)?;
    z.finish()?;
    Ok(out)
}

/// Imports a `.rbprofile`, or a zip/JSON with a Flarial config, into `profiles/`.
pub fn import_profile(paths: &Paths, file: &Path) -> Result<PathBuf> {
    let mut suite = crate::mods::flarial_suite::Suite::default();
    let mut keybinds = None;
    let bytes = std::fs::read(file)?;
    if bytes.starts_with(b"PK") {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
        let mut read = |n: &str| -> Option<serde_json::Value> {
            let i = (0..z.len()).find(|i| z.by_index_raw(*i).is_ok_and(|f| f.name().is_ok_and(|f| f == n || n == "*" && f.ends_with(".json"))))?;
            let mut s = Vec::new();
            z.by_index(i).ok()?.take(16 << 20).read_to_end(&mut s).ok()?;
            crate::assets::terrain::parse_jsonc(&s).ok()
        };
        if let Some(doc) = read("profile.json") {
            suite.load(doc.get("modules").context("profile.json has no modules")?);
            keybinds = doc.get("keybinds").cloned();
        } else {
            suite.from_flarial(&read("*").context("the archive contains no profile")?);
        }
    } else {
        suite.from_flarial(&crate::assets::terrain::parse_jsonc(&bytes).context("not a profile")?);
    }
    let name = sanitize(&file.file_stem().unwrap_or_default().to_string_lossy());
    let out = paths.dir("profiles").join(format!("{name}.json"));
    let doc = serde_json::json!({ "format": 1, "name": name, "modules": suite.save(), "keybinds": keybinds });
    crate::storage::paths::write_atomic(&out, &serde_json::to_vec_pretty(&doc)?)?;
    Ok(out)
}

/// Offers the user a second copy somewhere of their choice. Returns immediately.
pub fn offer_save_as(file: &Path) {
    let file = file.to_path_buf();
    #[cfg(not(target_os = "android"))]
    std::thread::spawn(move || {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let ext = file.extension().unwrap_or_default().to_string_lossy().into_owned();
        if let Some(dest) = rfd::FileDialog::new().set_file_name(name).add_filter(&ext, &[&ext]).save_file()
            && let Err(e) = std::fs::copy(&file, &dest)
        {
            log::error!("could not save {}: {e}", dest.display());
        }
    });
    #[cfg(target_os = "android")]
    if let Err(e) = crate::platform::create_document(&file) {
        log::error!("document picker: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_export_reimports() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::resolve(Some(dir.path())).unwrap();
        let w = crate::world::leveldb::create_world(&paths.worlds(), "Exp", 1, false, crate::world::worldgen::Generator::Flat).unwrap();
        let file = export_world(&paths, &w.dir, &w.name).unwrap();
        assert_eq!(file.extension().unwrap(), "mcworld");
        crate::packs::installer::install(&paths, &file).unwrap();
        assert_eq!(crate::world::leveldb::list_worlds(&paths.worlds()).len(), 2);
    }

    #[test]
    fn profile_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::resolve(Some(dir.path())).unwrap();
        let mut suite = crate::mods::flarial_suite::Suite::default();
        suite.get_mut("fps").unwrap().enabled = false;
        suite.get_mut("zoom").unwrap().enabled = true;
        let out = export_profile(&paths, "Mine", &suite, &Config::default()).unwrap();
        let text = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
        assert!(!text.contains("device_id"));
        let p = import_profile(&paths, &out).unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
        assert_eq!(doc["modules"]["fps"]["enabled"], false);
        assert_eq!(doc["modules"]["zoom"]["enabled"], true);
    }
}
