//! Installs the mod that ships inside the client as an ordinary entry of the player's mod list.
//!
//! The first start adds it enabled with the permissions it requests. Later clients replace its
//! file and add only permissions it newly requests, so the player's own choices stay. A player
//! who removes it does not get it back.

use super::registration::{selection, status::write_file};
use mod_host::{ModGrants, declarations_snapshot};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Empty when the client was built without `CINNABAR_BUILTIN_MOD`.
static COMPONENT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/builtin-mod.wasm"));
const COMPONENT_FILE: &str = "cinnabar-essentials.wasm";
/// Holds the digest of the last component installed from a client.
const MARKER_FILE: &str = "builtin-mod.sha256";
const REQUEST: &str = "builtin-mod";

/// Brings the player's copy in `mods` up to date before the mod list is first read.
pub(super) fn install(config: &Path, mods: &Path) -> Result<(), String> {
    if COMPONENT.is_empty() {
        return Ok(());
    }
    install_component(COMPONENT, config, mods)
}

fn install_component(component: &[u8], config: &Path, mods: &Path) -> Result<(), String> {
    let marker = config.join(MARKER_FILE);
    let digest = format!("{:x}", Sha256::digest(component));
    let installed = std::fs::read_to_string(&marker).ok();
    if installed.as_deref() == Some(digest.as_str()) {
        return Ok(());
    }
    let path = mods.join(COMPONENT_FILE);
    let write = |path: &Path, bytes: &[u8]| {
        write_file(path, bytes).map_err(|error| format!("{}: {error}", path.display()))
    };
    if installed.is_some() {
        if !path.exists() {
            return Ok(());
        }
        let before = requested(&std::fs::read(&path).map_err(|error| error.to_string())?);
        write(&path, component)?;
        let after = requested(component);
        for (index, capability) in ModGrants::CAPABILITIES.iter().enumerate() {
            if (capability.enabled)(&after) && !(capability.enabled)(&before) {
                selection::permission(config, &path, index, true, REQUEST.into())?;
            }
        }
    } else {
        write(&path, component)?;
        selection::allow_requested(config, &path, REQUEST.into())?;
        selection::select(config, &path, true, REQUEST.into())?;
    }
    write(&marker, digest.as_bytes())
}

/// The permissions a component declares; none when it declares none.
fn requested(component: &[u8]) -> ModGrants {
    declarations_snapshot(component)
        .and_then(|declared| declared.requested)
        .ok()
        .flatten()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasm_encoder::Encode;

    /// An empty component requesting `grants`.
    fn component(grants: &ModGrants) -> Vec<u8> {
        let mut bytes = wat::parse_str("(component)").unwrap();
        bytes.push(0);
        wasm_encoder::CustomSection {
            name: mod_api::REQUESTED_GRANTS_SECTION.into(),
            data: serde_json::to_vec(grants).unwrap().into(),
        }
        .encode(&mut bytes);
        bytes
    }

    fn grants(hud: bool, camera: bool, render: bool) -> ModGrants {
        ModGrants {
            hud,
            camera,
            render,
            ..Default::default()
        }
    }

    #[test]
    fn the_first_start_enables_it_and_updates_keep_the_players_choices() {
        let directory = tempfile::tempdir().unwrap();
        let (config, mods) = (
            directory.path().join("config"),
            directory.path().join("mods"),
        );
        let entry = || {
            let mut entries = selection::registered(&config);
            assert_eq!(entries.len(), 1);
            entries.remove(0).entry
        };
        let first = component(&grants(true, true, false));
        install_component(&first, &config, &mods).unwrap();
        assert!(entry().enabled);
        assert_eq!(entry().grants, grants(true, true, false));

        let path = mods.join(COMPONENT_FILE);
        let camera = ModGrants::CAPABILITIES
            .iter()
            .position(|capability| capability.name == "camera")
            .unwrap();
        selection::permission(&config, &path, camera, false, "player".into()).unwrap();
        selection::disable(&config, &path, "player".into()).unwrap();
        let second = component(&grants(true, true, true));
        install_component(&second, &config, &mods).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), second);
        assert!(!entry().enabled);
        assert_eq!(entry().grants, grants(true, false, true));
    }

    #[test]
    fn a_removed_mod_stays_removed() {
        let directory = tempfile::tempdir().unwrap();
        let (config, mods) = (
            directory.path().join("config"),
            directory.path().join("mods"),
        );
        install_component(&component(&grants(true, false, false)), &config, &mods).unwrap();
        std::fs::remove_file(mods.join(COMPONENT_FILE)).unwrap();
        install_component(&component(&grants(true, true, false)), &config, &mods).unwrap();
        assert!(!mods.join(COMPONENT_FILE).exists());
    }

    #[test]
    fn a_shipped_component_is_a_valid_mod_that_declares_its_permissions() {
        if COMPONENT.is_empty() {
            println!("skipped: missing fixture CINNABAR_BUILTIN_MOD");
            return;
        }
        mod_host::validate_source(COMPONENT).unwrap();
        assert!(requested(COMPONENT).hud);
        let directory = tempfile::tempdir().unwrap();
        let (config, mods) = (
            directory.path().join("config"),
            directory.path().join("mods"),
        );
        install(&config, &mods).unwrap();
        assert_eq!(std::fs::read(mods.join(COMPONENT_FILE)).unwrap(), COMPONENT);
    }
}
