//! Finds resource packs on Modrinth and downloads one, or a pack behind a pasted link.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use launcher::global_resources::Found;
use serde::Deserialize;
use sha2::{Digest, Sha512};
use url::Url;

use crate::remote_images::{self, Surface};

const API: &str = "https://api.modrinth.com/v2";
/// Where Modrinth serves the files its API names.
const FILE_HOST: &str = "cdn.modrinth.com";
const SITE_HOSTS: [&str; 2] = ["modrinth.com", "www.modrinth.com"];
/// The path of a resource pack's page, and the API's name for the kind.
const PROJECT_TYPE: &str = "resourcepack";
const MAX_REPLY_BYTES: usize = 2 * 1024 * 1024;
/// Results of one search.
const RESULTS: usize = 20;

/// One pack to download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A Modrinth project by id or slug; its newest listed version is taken.
    Project(String),
    /// An archive at an `https` address.
    Archive(Url),
}

impl Source {
    /// Reads a link pasted in place of a search; `None` when `text` is words to search for.
    pub fn link(text: &str) -> Option<Self> {
        let url = Url::parse(text.trim()).ok()?;
        if url.scheme() != "https" {
            return None;
        }
        if url
            .host_str()
            .is_some_and(|host| SITE_HOSTS.contains(&host))
        {
            let slug = url.path_segments()?.nth(1).filter(|slug| is_slug(slug))?;
            return Some(Self::Project(slug.to_owned()));
        }
        Some(Self::Archive(url))
    }
}

/// Whether `text` can stand in an API path as a project's id or slug.
fn is_slug(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.!@$()`+,\"".contains(&byte))
        && !text.bytes().all(|byte| byte == b'.')
}

#[derive(Deserialize)]
struct Hits {
    hits: Vec<Hit>,
}

#[derive(Deserialize)]
struct Hit {
    project_id: String,
    title: String,
    author: String,
    description: String,
    downloads: u64,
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
    size: usize,
    hashes: Hashes,
}

#[derive(Deserialize)]
struct Hashes {
    sha512: String,
}

/// The packs that best match `query`; the most downloaded ones for an empty query.
pub fn search(query: &str) -> Result<Vec<Found>> {
    found(&get(&search_url(query), MAX_REPLY_BYTES, false)?)
}

/// Downloads `source` into `folder`. The file keeps its published name, which names a Java pack.
pub fn fetch(source: &Source, folder: &Path) -> Result<PathBuf> {
    let (bytes, name) = match source {
        Source::Project(project) => {
            ensure!(is_slug(project), "That is not a Modrinth project");
            let url = Url::parse(&format!("{API}/project/{project}/version"))?;
            let file = newest_file(&get(&url, MAX_REPLY_BYTES, false)?)?;
            let bytes = get(&Url::parse(&file.url)?, file.size, false)?;
            ensure!(
                is_file(&file, &bytes),
                "The download did not match the published file"
            );
            (bytes, file.filename)
        }
        Source::Archive(url) => {
            let name = url.path_segments().and_then(|mut path| path.next_back());
            let name = name.unwrap_or_default().to_owned();
            (get(url, resource_pack::MAX_ARCHIVE_BYTES, true)?, name)
        }
    };
    let path = folder.join(file_name(&name)?);
    std::fs::write(&path, bytes)?;
    Ok(path)
}

fn search_url(query: &str) -> Url {
    let limit = RESULTS.to_string();
    let index = if query.is_empty() {
        "downloads"
    } else {
        "relevance"
    };
    let facets = format!(r#"[["project_type:{PROJECT_TYPE}"]]"#);
    let mut url = Url::parse(&format!("{API}/search")).expect("the API address is valid");
    url.query_pairs_mut()
        .append_pair("query", query)
        .append_pair("facets", &facets)
        .append_pair("index", index)
        .append_pair("limit", &limit);
    url
}

fn found(reply: &[u8]) -> Result<Vec<Found>> {
    let reply: Hits = serde_json::from_slice(reply).context("Modrinth sent an odd reply")?;
    Ok(reply
        .hits
        .into_iter()
        .take(RESULTS)
        .filter(|hit| is_slug(&hit.project_id))
        .map(|hit| Found {
            project: hit.project_id,
            title: hit.title,
            author: hit.author,
            summary: hit.description,
            downloads: hit.downloads,
        })
        .collect())
}

/// The main file of the newest version, which the API lists first.
fn newest_file(reply: &[u8]) -> Result<File> {
    let versions: Vec<Version> =
        serde_json::from_slice(reply).context("Modrinth sent an odd reply")?;
    let mut files = versions
        .into_iter()
        .map(|version| version.files)
        .find(|files| !files.is_empty())
        .context("This pack has no file to download")?;
    let primary = files.iter().position(|file| file.primary).unwrap_or(0);
    let file = files.swap_remove(primary);
    ensure!(
        Url::parse(&file.url)?.host_str() == Some(FILE_HOST),
        "This pack is not hosted on Modrinth"
    );
    ensure!(
        file.size <= resource_pack::MAX_ARCHIVE_BYTES,
        "This pack is too large to import"
    );
    Ok(file)
}

/// Whether `bytes` are the published `file`.
fn is_file(file: &File, bytes: &[u8]) -> bool {
    bytes.len() == file.size
        && format!("{:x}", Sha512::digest(bytes)).eq_ignore_ascii_case(&file.hashes.sha512)
}

/// A plain archive name the importer accepts, from a published or linked one.
fn file_name(name: &str) -> Result<String> {
    let name: String = name
        .chars()
        .map(|character| match character {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '%' => '_',
            character if character.is_control() => '_',
            character => character,
        })
        .collect();
    let extension = Path::new(&name).extension().and_then(|part| part.to_str());
    if name.len() > 200
        || !extension.is_some_and(|extension| {
            resource_pack::PACK_IMPORT_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
        })
    {
        bail!("The link does not lead to a pack file");
    }
    Ok(name)
}

/// Fetches a public address; only a player's own link may redirect. Blocks: run it off the frame.
fn get(url: &Url, max_bytes: usize, redirects: bool) -> Result<Vec<u8>> {
    let surface = Surface {
        max_bytes,
        max_files: 0,
        max_dir_bytes: 0,
        max_url_bytes: 0,
        max_redirects: if redirects { 5 } else { 0 },
        timeout: Duration::from_secs(if max_bytes > MAX_REPLY_BYTES { 300 } else { 20 }),
        user_agent: Some(launcher::PRODUCT_USER_AGENT),
        extension: None,
        https_only: true,
        public_hosts: true,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let client = remote_images::client(&surface).context("Could not start the download")?;
        Ok(remote_images::download(&client, &surface, url.as_str(), true).await?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_name_a_project_or_an_archive_and_words_do_not() {
        let project = |slug: &str| Some(Source::Project(slug.to_owned()));
        for (text, source) in [
            (
                "https://modrinth.com/resourcepack/faithful-32x",
                project("faithful-32x"),
            ),
            (
                " https://modrinth.com/resourcepack/faithful-32x/version/1 ",
                project("faithful-32x"),
            ),
            ("https://modrinth.com/", None),
            ("http://example.com/pack.zip", None),
            ("faithful 32x", None),
            ("file:///etc/passwd", None),
        ] {
            assert_eq!(Source::link(text), source, "{text}");
        }
        assert!(matches!(
            Source::link("https://example.com/a/pack.zip?x=1"),
            Some(Source::Archive(_))
        ));
    }

    #[test]
    fn a_search_asks_for_resource_packs_and_keeps_what_the_list_shows() {
        let url = search_url("bare & bones");
        let pairs: Vec<_> = url.query_pairs().collect();
        assert_eq!(pairs[0].1, "bare & bones");
        assert_eq!(pairs[1].1, r#"[["project_type:resourcepack"]]"#);
        let reply = br#"{"hits":[
            {"project_id":"AABBCCDD","slug":"x","title":"Bones","author":"Sam",
             "description":"Clean","downloads":12,"icon_url":null},
            {"project_id":"../x","title":"","author":"","description":"","downloads":0}
        ],"offset":0,"limit":20,"total_hits":2}"#;
        let packs = found(reply).unwrap();
        assert_eq!(packs.len(), 1);
        assert_eq!(
            (packs[0].project.as_str(), packs[0].downloads),
            ("AABBCCDD", 12)
        );
        assert!(found(b"[]").is_err());
    }

    #[test]
    fn the_newest_main_file_is_taken_only_from_modrinth_and_only_as_published() {
        let reply = |host: &str| {
            format!(
                r#"[{{"files":[]}},{{"files":[
                {{"url":"https://{host}/a","filename":"other.zip","primary":false,"size":1,
                  "hashes":{{"sha512":""}}}},
                {{"url":"https://{host}/b","filename":"Pack.zip","primary":true,"size":3,
                  "hashes":{{"sha512":"ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"}}}}
                ]}}]"#
            )
        };
        let file = newest_file(reply(FILE_HOST).as_bytes()).unwrap();
        assert_eq!(file.filename, "Pack.zip");
        assert!(is_file(&file, b"abc"));
        assert!(!is_file(&file, b"abd"));
        assert!(newest_file(reply("example.com").as_bytes()).is_err());
        assert!(newest_file(b"[]").is_err());
    }

    #[test]
    fn downloads_keep_their_name_but_never_a_path() {
        assert_eq!(file_name("Faithful 32x.zip").unwrap(), "Faithful 32x.zip");
        assert_eq!(file_name("../a.zip").unwrap(), ".._a.zip");
        for name in ["", "page.html", "pack"] {
            assert!(file_name(name).is_err(), "{name}");
        }
    }
}
