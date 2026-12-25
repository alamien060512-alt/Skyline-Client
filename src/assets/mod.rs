//! Vanilla assets. RustBedrock ships none: after the user accepts the Minecraft EULA, Mojang's
//! public `bedrock-samples` release is downloaded, checked against a pinned SHA-256 and unpacked
//! into `vanilla_cache/`.
pub mod downloader;
pub mod icon;
pub mod terrain;
