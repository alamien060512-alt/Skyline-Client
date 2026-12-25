//! Modrinth resource-pack / shader browser and direct URL downloads.

use crate::storage::paths::sanitize;
use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use serde::Deserialize;
use sha2::Digest;
use std::path::{Path, PathBuf};

const API: &str = "https://api.modrinth.com/v2";
const MAX_DOWNLOAD: u64 = 1 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectType {
    ResourcePack,
    Shader,
}
impl ProjectType {
    fn facet(self) -> &'static str {
        match self {
            Self::ResourcePack => "resourcepack",
            Self::Shader => "shader",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Hit {
    pub project_id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub downloads: u64,
}

#[derive(Deserialize)]
struct Search {
    hits: Vec<Hit>,
}

#[derive(Deserialize)]
struct Version {
    files: Vec<File>,
}
#[derive(Deserialize)]
struct File {
    url: String,
    filename: String,
    primary: bool,
    hashes: Hashes,
}
#[derive(Deserialize)]
struct Hashes {
    sha512: String,
}

pub async fn search(query: &str, kind: ProjectType) -> Result<Vec<Hit>> {
    let facets = format!("[[\"project_type:{}\"]]", kind.facet());
    let r: Search = crate::net::http()
        .get(format!("{API}/search"))
        .query(&[("query", query), ("facets", &facets), ("limit", "30")])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(r.hits)
}

/// Downloads a project's newest version and verifies Modrinth's SHA-512.
pub async fn download(project: &str, dir: &Path) -> Result<PathBuf> {
    ensure!(project.chars().all(|c| c.is_ascii_alphanumeric()), "invalid project id");
    let versions: Vec<Version> = crate::net::http().get(format!("{API}/project/{project}/version")).send().await?.error_for_status()?.json().await?;
    let mut files = versions.into_iter().next().context("the project has no versions")?.files;
    let i = files.iter().position(|f| f.primary).unwrap_or(0);
    ensure!(!files.is_empty(), "the version has no files");
    let f = files.swap_remove(i);
    fetch(&f.url, &dir.join(sanitize(&f.filename)), Some(&f.hashes.sha512)).await
}

/// Downloads any `https://` pack URL.
pub async fn download_url(url: &str, dir: &Path) -> Result<PathBuf> {
    let name = url.split(['?', '#']).next().and_then(|u| u.rsplit('/').next()).filter(|n| n.contains('.')).unwrap_or("download.zip");
    fetch(url, &dir.join(sanitize(&crate::cli::percent_decode(name))), None).await
}

async fn fetch(url: &str, dest: &Path, sha512: Option<&str>) -> Result<PathBuf> {
    ensure!(url.starts_with("https://"), "only https:// downloads are allowed");
    let resp = crate::net::http().get(url).send().await?.error_for_status()?;
    ensure!(resp.content_length().is_none_or(|n| n < MAX_DOWNLOAD), "the file is too large");
    let mut data = Vec::new();
    let mut body = resp.bytes_stream();
    while let Some(c) = body.next().await {
        data.extend_from_slice(&c?);
        ensure!((data.len() as u64) < MAX_DOWNLOAD, "the file is too large");
    }
    if let Some(want) = sha512 {
        let got: String = sha2::Sha512::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        if !got.eq_ignore_ascii_case(want) {
            bail!("checksum mismatch for {url}");
        }
    }
    std::fs::write(dest, data)?;
    Ok(dest.to_path_buf())
}
