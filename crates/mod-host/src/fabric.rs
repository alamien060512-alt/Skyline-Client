//! Mods laid out for Fabric Loader: a folder, `.jar` or `.zip` with a `fabric.mod.json`.
//!
//! The manifest follows Fabric's own format. Its client entrypoint names a WebAssembly component
//! instead of a Java class; Java code cannot run here, so such a mod is refused by name.

use crate::{MAX_COMPONENT_BYTES, ModGrants, declarations_snapshot, local_files::Directory};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::Deserialize;
use std::{collections::BTreeMap, io::Read, path::Path};
use wasm_encoder::Encode;

/// The manifest at the root of a Fabric mod.
pub const MANIFEST: &str = "fabric.mod.json";
const MAX_MANIFEST_BYTES: usize = 64 * 1024;
/// The manifest format this reads, Fabric's only current one.
const SCHEMA_VERSION: u32 = 1;
/// Keys of `custom` that only this client reads.
const CUSTOM_GRANTS: &str = "cinnabar:grants";

/// A Fabric mod as one component that carries the manifest's facts and permission request.
#[derive(Debug)]
pub struct FabricMod {
    pub id: String,
    pub component: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u32,
    id: String,
    version: String,
    name: Option<String>,
    description: Option<String>,
    #[serde(default)]
    authors: Vec<Person>,
    license: Option<OneOrMany>,
    icon: Option<Icon>,
    #[serde(default)]
    entrypoints: BTreeMap<String, Vec<Entrypoint>>,
    #[serde(default)]
    custom: BTreeMap<String, serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Person {
    Name(String),
    Contact { name: String },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

/// One path, or paths by icon width.
#[derive(Deserialize)]
#[serde(untagged)]
enum Icon {
    One(String),
    Sizes(BTreeMap<String, String>),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Entrypoint {
    Path(String),
    Adapted { value: String },
}

impl Entrypoint {
    fn path(&self) -> &str {
        match self {
            Self::Path(path) | Self::Adapted { value: path } => path,
        }
    }
}

impl Manifest {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let manifest: Self = serde_json::from_slice(bytes).context(MANIFEST)?;
        ensure!(
            manifest.schema_version == SCHEMA_VERSION,
            "{MANIFEST} has schema version {}, not {SCHEMA_VERSION}",
            manifest.schema_version
        );
        let id = manifest.id.as_bytes();
        ensure!(
            (2..=64).contains(&id.len())
                && id[0].is_ascii_lowercase()
                && id.iter().all(|byte| {
                    byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains(byte)
                }),
            "{MANIFEST} has an invalid id"
        );
        Ok(manifest)
    }

    /// The component a client loads: Fabric runs `main` everywhere and `client` on clients.
    fn component(&self) -> Result<&str> {
        let mut java = false;
        for entrypoint in ["client", "main"]
            .into_iter()
            .filter_map(|name| self.entrypoints.get(name))
            .flatten()
        {
            if entrypoint.path().ends_with(".wasm") {
                return Ok(entrypoint.path());
            }
            java = true;
        }
        if java {
            bail!(
                "{} is a Java mod, and only WebAssembly mods run here",
                self.id
            );
        }
        bail!("{} names no client or main entrypoint", self.id)
    }
}

/// Bounded reads from a mod's folder or archive.
enum Source {
    Folder(Directory),
    Archive(zip::ZipArchive<std::fs::File>),
}

impl Source {
    fn open(path: &Path) -> Result<Self> {
        if path.is_dir() {
            return Ok(Self::Folder(Directory::open(path)?));
        }
        let archive = zip::ZipArchive::new(std::fs::File::open(path)?)?;
        Ok(Self::Archive(archive))
    }

    fn read(&mut self, name: &str, limit: usize) -> Result<Vec<u8>> {
        match self {
            Self::Folder(folder) => Ok(folder.read(Path::new(name), limit)?),
            Self::Archive(archive) => {
                let mut bytes = Vec::new();
                archive
                    .by_name(name)?
                    .take(limit as u64 + 1)
                    .read_to_end(&mut bytes)?;
                ensure!(bytes.len() <= limit, "{name} is larger than {limit} bytes");
                Ok(bytes)
            }
        }
    }
}

/// Whether `path` could hold a Fabric mod, without opening it.
pub fn is_candidate(path: &Path) -> bool {
    if path.is_dir() {
        return path.join(MANIFEST).is_file();
    }
    path.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("jar") || extension.eq_ignore_ascii_case("zip")
    })
}

/// Reads the mod at `path`. Facts the component already declares are kept.
pub fn read(path: &Path) -> Result<FabricMod> {
    let mut source = Source::open(path)?;
    let manifest = Manifest::parse(&source.read(MANIFEST, MAX_MANIFEST_BYTES)?)?;
    let name = manifest.component()?;
    let mut component = source
        .read(name, MAX_COMPONENT_BYTES)
        .with_context(|| format!("read {name}"))?;
    let declared = declarations_snapshot(&component)?;
    let has_request = declared.requested?.is_some();
    let metadata = declared.metadata;
    let people: Vec<_> = manifest
        .authors
        .iter()
        .map(|person| match person {
            Person::Name(name) | Person::Contact { name } => name.as_str(),
        })
        .collect();
    let license = manifest.license.as_ref().map(|license| match license {
        OneOrMany::One(license) => license.clone(),
        OneOrMany::Many(licenses) => licenses.join(" AND "),
    });
    if metadata.name.is_none() {
        let mut names = wasm_encoder::ComponentNameSection::new();
        names.component(manifest.name.as_ref().unwrap_or(&manifest.id));
        component.push(wasm_encoder::ComponentSectionId::CoreCustom.into());
        names.encode(&mut component);
    }
    let mut add = |missing: bool, section: &str, data: &[u8]| {
        if missing && !data.is_empty() {
            component.push(wasm_encoder::ComponentSectionId::CoreCustom.into());
            wasm_encoder::CustomSection {
                name: section.into(),
                data: data.into(),
            }
            .encode(&mut component);
        }
    };
    add(
        metadata.version.is_none(),
        "version",
        manifest.version.as_bytes(),
    );
    let description = manifest.description.unwrap_or_default();
    add(
        metadata.description.is_none(),
        "description",
        description.as_bytes(),
    );
    add(
        metadata.authors.is_none(),
        "authors",
        people.join(", ").as_bytes(),
    );
    add(
        metadata.licenses.is_none(),
        "licenses",
        license.unwrap_or_default().as_bytes(),
    );
    if declared.id.is_none() && mod_api::is_mod_id(&manifest.id) {
        add(true, mod_api::MOD_ID_SECTION, manifest.id.as_bytes());
    }
    let icon = manifest.icon.and_then(|icon| match icon {
        Icon::One(path) => Some(path),
        Icon::Sizes(sizes) => sizes.into_values().next(),
    });
    if metadata.icon.is_none()
        && let Some(icon) = icon.and_then(|icon| source.read(&icon, mod_api::MAX_ICON_BYTES).ok())
    {
        add(true, mod_api::ICON_SECTION, &icon);
    }
    if let Some(grants) = manifest.custom.get(CUSTOM_GRANTS) {
        ensure!(
            !has_request,
            "{CUSTOM_GRANTS} repeats the component's request"
        );
        serde_json::from_value::<ModGrants>(grants.clone()).context(CUSTOM_GRANTS)?;
        add(
            true,
            mod_api::REQUESTED_GRANTS_SECTION,
            &serde_json::to_vec(grants)?,
        );
    }
    // The host's own reader has the last word on what was added.
    declarations_snapshot(&component)?
        .requested
        .map_err(|error| anyhow!("{CUSTOM_GRANTS}: {error}"))?;
    Ok(FabricMod {
        id: manifest.id,
        component,
    })
}

#[cfg(test)]
mod tests;
