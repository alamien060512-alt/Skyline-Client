//! Gives the Windows client the 8 MiB main-thread stack macOS and Linux provide by default, and
//! packs the mod that ships inside the client.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use wasm_encoder::Encode;

/// The core module of the built-in mod. Packaged builds set it; without it the client has none.
const MODULE_ENV: &str = "CINNABAR_BUILTIN_MOD";
/// The stable identity servers and saved settings know the built-in mod by.
const MOD_ID: &str = "cinnabar.essentials";
const GRANTS: &str = "../mods/essentials/grants.json";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
    println!("cargo:rerun-if-env-changed={MODULE_ENV}");
    let component = std::env::var_os(MODULE_ENV)
        .filter(|path| !path.is_empty())
        .map_or_else(Vec::new, |path| pack(Path::new(&path)));
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    std::fs::write(out.join("builtin-mod.wasm"), component).expect("the built-in mod is written");
}

/// Turns the core module into a component that declares its identity and requested grants.
fn pack(module: &Path) -> Vec<u8> {
    println!("cargo:rerun-if-changed={}", module.display());
    println!("cargo:rerun-if-changed={GRANTS}");
    let core = std::fs::read(module)
        .unwrap_or_else(|error| panic!("{MODULE_ENV}: {}: {error}", module.display()));
    let mut component = wit_component::ComponentEncoder::default()
        .validate(true)
        .module(&core)
        .and_then(|mut encoder| encoder.encode())
        .unwrap_or_else(|error| panic!("{MODULE_ENV} is not a mod: {error:#}"));
    let grants = std::fs::read(GRANTS).expect("the built-in mod's grants are readable");
    for (name, data) in [
        (mod_api::MOD_ID_SECTION, MOD_ID.as_bytes()),
        (mod_api::REQUESTED_GRANTS_SECTION, grants.as_slice()),
    ] {
        component.push(0);
        wasm_encoder::CustomSection {
            name: Cow::Borrowed(name),
            data: Cow::Borrowed(data),
        }
        .encode(&mut component);
    }
    component
}
