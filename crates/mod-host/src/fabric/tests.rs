use super::*;
use std::io::Write;

const MANIFEST_JSON: &str = r#"{
    "schemaVersion": 1,
    "id": "zoom-plus",
    "version": "1.2.0",
    "name": "Zoom Plus",
    "description": "Smooth zoom",
    "authors": ["Alex", {"name": "Sam", "contact": {}}],
    "license": ["MIT", "Apache-2.0"],
    "environment": "client",
    "entrypoints": {"client": ["zoom.wasm"], "main": ["example.Main"]},
    "depends": {"fabricloader": "*"},
    "custom": {"cinnabar:grants": {"hud": true}}
}"#;

/// Files of a mod folder.
fn folder(manifest: &str, component: &[u8]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(MANIFEST), manifest).unwrap();
    std::fs::write(dir.path().join("zoom.wasm"), component).unwrap();
    dir
}

fn empty() -> Vec<u8> {
    wat::parse_str("(component)").unwrap()
}

#[test]
fn a_folder_and_an_archive_give_the_same_component() {
    let dir = folder(MANIFEST_JSON, &empty());
    assert!(is_candidate(dir.path()));
    let loaded = read(dir.path()).unwrap();
    assert_eq!(loaded.id, "zoom-plus");
    let declared = declarations_snapshot(&loaded.component).unwrap();
    let metadata = declared.metadata;
    assert_eq!(metadata.name.as_deref(), Some("Zoom Plus"));
    assert_eq!(metadata.version.as_deref(), Some("1.2.0"));
    assert_eq!(metadata.description.as_deref(), Some("Smooth zoom"));
    assert_eq!(metadata.authors.as_deref(), Some("Alex, Sam"));
    assert_eq!(metadata.licenses.as_deref(), Some("MIT AND Apache-2.0"));
    let grants = declared.requested.unwrap().unwrap();
    assert!(grants.hud && !grants.camera);

    let jar = dir.path().join("zoom.jar");
    let mut archive = zip::ZipWriter::new(std::fs::File::create(&jar).unwrap());
    for name in [MANIFEST, "zoom.wasm"] {
        archive
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        archive
            .write_all(&std::fs::read(dir.path().join(name)).unwrap())
            .unwrap();
    }
    archive.finish().unwrap();
    assert!(is_candidate(&jar));
    assert_eq!(read(&jar).unwrap().component, loaded.component);
}

#[test]
fn java_mods_and_bad_manifests_are_refused() {
    let refused = |manifest: &str| {
        let dir = folder(manifest, &empty());
        format!("{:#}", read(dir.path()).unwrap_err())
    };
    let java = MANIFEST_JSON.replace("zoom.wasm", "example.Client");
    assert!(refused(&java).contains("zoom-plus is a Java mod"));
    for (from, to) in [
        ("\"schemaVersion\": 1", "\"schemaVersion\": 0"),
        ("\"id\": \"zoom-plus\"", "\"id\": \"../zoom\""),
        ("zoom.wasm", "../zoom.wasm"),
        ("\"hud\": true", "\"unknown\": true"),
    ] {
        assert!(MANIFEST_JSON.contains(from));
        refused(&MANIFEST_JSON.replace(from, to));
    }
}

#[test]
fn a_component_that_requests_permissions_keeps_its_own_request() {
    let mut component = empty();
    component.push(wasm_encoder::ComponentSectionId::CoreCustom.into());
    wasm_encoder::CustomSection {
        name: mod_api::REQUESTED_GRANTS_SECTION.into(),
        data: br#"{"camera":true}"#.into(),
    }
    .encode(&mut component);
    let error = read(folder(MANIFEST_JSON, &component).path()).unwrap_err();
    assert!(error.to_string().contains("repeats"));
    let manifest = MANIFEST_JSON.replace(CUSTOM_GRANTS, "example:other");
    let loaded = read(folder(&manifest, &component).path()).unwrap();
    let declared = declarations_snapshot(&loaded.component).unwrap();
    assert!(declared.requested.unwrap().unwrap().camera);
}
