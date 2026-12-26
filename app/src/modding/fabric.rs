//! Adds mods from the `mods` folder of `games/com.mojang` to the player's mod list.
//!
//! Each arrives switched off and without permissions, so the player chooses both in the Mods
//! menu as for any other mod. A changed source replaces the copy; a copy the player removed
//! stays removed.

use super::registration::status::write_file;
use bevy::log::{info, warn};
use launcher::install_layout::InstallLayout;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Where a game-data folder holds mods, and where this client keeps a folder of its own.
const FOLDER: &str = "mods";
const OWN_ROOT: &str = "games/com.mojang";
/// The digest of each installed mod by id.
const INSTALLED_FILE: &str = "fabric-mods.json";
/// Most mods read from one folder.
const MAX_MODS: usize = 64;

/// Looks for mods off the main thread; the mod list picks up what it copies.
pub(super) fn install_in_background(layout: &InstallLayout) {
    let own = layout.user_data_root.join(OWN_ROOT);
    let (config, mods) = (layout.user_config_root.clone(), layout.mods_dir());
    let spawned = std::thread::Builder::new()
        .name("fabric-mods".into())
        .spawn(move || {
            let folders = std::iter::once(own)
                .chain(launcher_host::minecraft_import::game_data_roots())
                .map(|root| root.join(FOLDER));
            for line in install(folders, &config, &mods) {
                match line {
                    Ok(id) => info!("Added Fabric mod {id}; turn it on in the Mods menu"),
                    Err(error) => warn!("Fabric mod skipped: {error}"),
                }
            }
        });
    if let Err(error) = spawned {
        warn!("Fabric mods not read: {error}");
    }
}

/// Copies new and changed mods into `mods`, returning each copied id or what went wrong.
fn install(
    folders: impl IntoIterator<Item = PathBuf>,
    config: &Path,
    mods: &Path,
) -> Vec<Result<String, String>> {
    let record = config.join(INSTALLED_FILE);
    let mut installed: BTreeMap<String, String> = std::fs::read(&record)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut lines = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for path in folders.into_iter().flat_map(|folder| candidates(&folder)) {
        let found = match mod_host::fabric::read(&path) {
            Ok(found) => found,
            Err(error) => {
                lines.push(Err(format!("{}: {error:#}", path.display())));
                continue;
            }
        };
        // The first folder that has a mod owns it.
        if !seen.insert(found.id.clone()) {
            continue;
        }
        let digest = format!("{:x}", Sha256::digest(&found.component));
        let copy = mods.join(format!("fabric-{}.wasm", found.id));
        let known = installed.get(&found.id);
        if known == Some(&digest) || (known.is_some() && !copy.exists()) {
            continue;
        }
        installed.insert(found.id.clone(), digest);
        let written = write_file(&copy, &found.component).and_then(|()| {
            let bytes = serde_json::to_vec(&installed).map_err(std::io::Error::from)?;
            write_file(&record, &bytes)
        });
        lines.push(match written {
            Ok(()) => Ok(found.id),
            Err(error) => {
                installed.remove(&found.id);
                Err(format!("{}: {error}", copy.display()))
            }
        });
    }
    lines
}

/// The folders and archives in `folder` that may be mods, in name order.
fn candidates(folder: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| mod_host::fabric::is_candidate(path))
        .collect();
    paths.sort();
    paths.truncate(MAX_MODS);
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a mod folder holding an empty component.
    fn add(folder: &Path, id: &str, version: &str) {
        let dir = folder.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = serde_json::json!({
            "schemaVersion": 1, "id": id, "version": version,
            "entrypoints": {"client": ["mod.wasm"]},
        });
        std::fs::write(
            dir.join(mod_host::fabric::MANIFEST),
            manifest.to_string().as_bytes(),
        )
        .unwrap();
        std::fs::write(dir.join("mod.wasm"), wat::parse_str("(component)").unwrap()).unwrap();
    }

    #[test]
    fn mods_are_copied_once_updated_when_changed_and_stay_removed() {
        let root = tempfile::tempdir().unwrap();
        let [first, second, config, mods] =
            ["first", "second", "config", "list"].map(|name| root.path().join(name));
        for folder in [&config, &mods] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let run = || install([first.clone(), second.clone()], &config, &mods);
        assert!(run().is_empty(), "missing folders are not an error");
        add(&first, "zoom", "1.0.0");
        add(&second, "zoom", "9.0.0");
        std::fs::create_dir_all(first.join("notes")).unwrap();
        std::fs::write(first.join("broken.jar"), b"not an archive").unwrap();
        let lines = run();
        assert_eq!(lines.iter().flatten().collect::<Vec<_>>(), ["zoom"]);
        assert_eq!(lines.iter().filter(|line| line.is_err()).count(), 1);
        let copy = mods.join("fabric-zoom.wasm");
        let before = std::fs::read(&copy).unwrap();
        assert!(run().iter().all(Result::is_err), "nothing changed");

        add(&first, "zoom", "1.1.0");
        assert_eq!(run().iter().flatten().count(), 1);
        assert_ne!(std::fs::read(&copy).unwrap(), before);

        std::fs::remove_file(&copy).unwrap();
        add(&first, "zoom", "1.2.0");
        assert_eq!(run().iter().flatten().count(), 0);
        assert!(!copy.exists());
    }
}
