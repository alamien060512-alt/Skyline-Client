//! Checks against real services. Run by hand: `cargo test --test online -- --ignored`.

use rustbedrock::assets::downloader::{self, Progress};
use rustbedrock::packs::modrinth::{self, ProjectType};
use rustbedrock::packs::{PackStack, installer};
use rustbedrock::storage::paths::Paths;

/// About 160 MB from Mojang's public GitHub release.
#[test]
#[ignore = "large download"]
fn vanilla_assets_download_verify_and_load() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::resolve(Some(dir.path())).unwrap();
    let d = downloader::start(&paths);
    for p in &d.events {
        match p {
            Progress::Done => break,
            Progress::Failed(e) => panic!("{e}"),
            _ => {}
        }
    }
    assert!(downloader::is_ready(&paths));
    assert!(downloader::load_block_states(&paths).unwrap() > 20_000);
    let packs = PackStack::load(&paths, &Default::default());
    assert!(packs.block_texture(Some("textures/blocks/stone"), &[]).is_some());
}

#[test]
#[ignore = "uses the network"]
fn modrinth_search_and_install() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::resolve(Some(dir.path())).unwrap();
    let file = rustbedrock::net::runtime().block_on(async {
        let hits = modrinth::search("faithful", ProjectType::ResourcePack).await.unwrap();
        assert!(!hits.is_empty());
        modrinth::download(&hits[0].project_id, dir.path()).await.unwrap()
    });
    installer::install(&paths, &file).unwrap();
    assert_eq!(rustbedrock::packs::list(&paths).len(), 1);
}
