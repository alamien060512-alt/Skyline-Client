//! EULA-gated download of Mojang's public sample pack.

use crate::storage::paths::{Paths, safe_join};
use anyhow::{Context, Result, bail, ensure};
use crossbeam_channel::{Receiver, Sender, unbounded};
use futures_util::StreamExt;
use sha2::Digest;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub const EULA_URL: &str = "https://www.minecraft.net/eula";
pub const TAG: &str = "v1.26.70.3";
const ARCHIVE: &str = "bedrock-samples-v1.26.70.3-full.zip";
const URL: &str = "https://github.com/Mojang/bedrock-samples/releases/download/v1.26.70.3/bedrock-samples-v1.26.70.3-full.zip";
const SHA256: &str = "59544a21ded3fe7dc1ba94b9c64b1dc1d8e1faf606d935af2919ad977890f3f7";
const MAX_ARCHIVE: u64 = 2 << 30;
const STAMP: &str = ".complete";

pub const CONSENT: &str = "RustBedrock is for people who own Minecraft and contains no Minecraft files. \
To show the real textures it needs Mojang's public sample resource pack, which is downloaded once from \
github.com/Mojang/bedrock-samples and never redistributed.\n\nBy continuing you confirm that you own Minecraft \
and accept the Minecraft End User License Agreement.";

#[derive(Clone, Debug)]
pub enum Progress {
    Downloading { done: u64, total: Option<u64> },
    Verifying,
    Unpacking { done: usize, total: usize },
    Done,
    Failed(String),
}

pub struct Download {
    pub events: Receiver<Progress>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Download {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn cache_dir(paths: &Paths) -> PathBuf {
    paths.dir("vanilla_cache").join(TAG)
}
pub fn is_ready(paths: &Paths) -> bool {
    std::fs::read_to_string(cache_dir(paths).join(STAMP)).is_ok_and(|s| s.trim() == SHA256)
}

/// Starts the download. Callers must have recorded the user's EULA acceptance first.
pub fn start(paths: &Paths) -> Download {
    let (tx, events) = unbounded();
    let cancel = Arc::new(AtomicBool::new(false));
    let (dir, flag) = (cache_dir(paths), cancel.clone());
    crate::net::runtime().spawn(async move {
        let result = async {
            let zip = dir.with_file_name(ARCHIVE);
            fetch(&zip, &tx, &flag).await?;
            let (tx, dir) = (tx.clone(), dir.clone());
            tokio::task::spawn_blocking(move || {
                unpack(&zip, &dir, &tx)?;
                let _ = std::fs::remove_file(&zip);
                anyhow::Ok(())
            })
            .await?
        }
        .await;
        let _ = tx.send(match result {
            Ok(()) => Progress::Done,
            Err(e) => Progress::Failed(format!("{e:#}")),
        });
    });
    Download { events, cancel }
}

async fn fetch(dest: &Path, tx: &Sender<Progress>, cancel: &AtomicBool) -> Result<()> {
    if dest.is_file() && file_sha256(dest)? == SHA256 {
        return Ok(());
    }
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p)?;
    }
    let part = dest.with_extension("part");
    let resp = crate::net::http().get(URL).send().await.context("download failed")?.error_for_status()?;
    let total = resp.content_length();
    ensure!(total.is_none_or(|t| t < MAX_ARCHIVE), "the archive is unexpectedly large");
    let mut file = std::fs::File::create(&part)?;
    let mut hash = sha2::Sha256::new();
    let (mut done, mut reported) = (0u64, 0u64);
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        if cancel.load(Ordering::Relaxed) {
            let _ = std::fs::remove_file(&part);
            bail!("cancelled");
        }
        let chunk = chunk.context("download interrupted")?;
        file.write_all(&chunk)?;
        hash.update(&chunk);
        done += chunk.len() as u64;
        ensure!(done < MAX_ARCHIVE, "the archive is unexpectedly large");
        if done - reported > 1 << 20 {
            reported = done;
            let _ = tx.send(Progress::Downloading { done, total });
        }
    }
    file.sync_all()?;
    drop(file);
    let _ = tx.send(Progress::Verifying);
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != SHA256 {
        let _ = std::fs::remove_file(&part);
        bail!("checksum mismatch: the download is corrupt or was altered");
    }
    std::fs::rename(part, dest)?;
    Ok(())
}

fn file_sha256(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut hash = sha2::Sha256::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The archive's files we use, relative to the cache directory.
fn wanted(name: &str) -> Option<&str> {
    let at = name.find("resource_pack/").or_else(|| name.find("metadata/vanilladata_modules/"))?;
    let rel = &name[at..];
    let keep = rel.starts_with("metadata/vanilladata_modules/mojang-")
        || rel.starts_with("resource_pack/textures/blocks/")
        || rel.starts_with("resource_pack/textures/items/")
        || rel.starts_with("resource_pack/textures/entity/")
        || rel.starts_with("resource_pack/textures/colormap/")
        || rel.starts_with("resource_pack/textures/environment/")
        || rel.starts_with("resource_pack/models/")
        || rel.starts_with("resource_pack/texts/en_US")
        || (rel.starts_with("resource_pack/textures/") && rel.ends_with(".json"))
        || (rel.starts_with("resource_pack/") && rel.matches('/').count() == 1);
    (keep && !rel.ends_with('/')).then_some(rel)
}

fn unpack(zip: &Path, dir: &Path, tx: &Sender<Progress>) -> Result<()> {
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(zip)?))?;
    let tmp = dir.with_extension("tmp");
    let _ = std::fs::remove_dir_all(&tmp);
    let total = archive.len();
    let mut kept = 0;
    for i in 0..total {
        let mut e = archive.by_index(i)?;
        let Some(rel) = wanted(&e.name()?).map(str::to_string) else { continue };
        let out = safe_join(&tmp, &rel).context("unsafe path in archive")?;
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::io::copy(&mut e, &mut std::fs::File::create(out)?)?;
        kept += 1;
        if i % 100 == 0 {
            let _ = tx.send(Progress::Unpacking { done: i, total });
        }
    }
    ensure!(kept > 1000, "the archive layout changed; only {kept} usable files were found");
    std::fs::write(tmp.join(STAMP), SHA256)?;
    let _ = std::fs::remove_dir_all(dir);
    std::fs::rename(&tmp, dir)?;
    Ok(())
}

/// Loads the vanilla block-state table so hashed network IDs resolve.
pub fn load_block_states(paths: &Paths) -> Result<usize> {
    let file = cache_dir(paths).join("metadata/vanilladata_modules/mojang-blocks.json");
    let bytes = std::fs::read(&file).with_context(|| file.display().to_string())?;
    crate::world::block::registry_mut().load_vanilla(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter() {
        assert_eq!(wanted("x/resource_pack/textures/blocks/a.png"), Some("resource_pack/textures/blocks/a.png"));
        assert_eq!(wanted("resource_pack/blocks.json"), Some("resource_pack/blocks.json"));
        assert_eq!(wanted("x/resource_pack/sounds/a.fsb"), None);
        assert_eq!(wanted("x/behavior_pack/a.json"), None);
    }
}
