//! Cosmetic relay client: lets RustBedrock players see each other's custom skins and capes even
//! where the game server strips them.
//!
//! Nothing is contacted unless the user enters a relay URL. The protocol is plain HTTPS:
//!
//! * `PUT  {base}/v1/blobs/{sha256}`    PNG bytes (idempotent, content addressed)
//! * `PUT  {base}/v1/players/{xuid}`    `{"skin": sha256, "cape": sha256|null, "slim": bool}`
//! * `POST {base}/v1/players/query`     `{"xuids": [..]}` -> `{"players": {xuid: {...}}}`
//! * `GET  {base}/v1/blobs/{sha256}`
//!
//! No account token is ever sent, because that would hand it to a third party. A relay therefore
//! cannot tell who owns an XUID and should only be shared among people who trust each other.

use crate::util::sha256_hex;
use crate::world::events::SkinData;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

const MAX_BLOB: usize = 2 << 20;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Cosmetics {
    pub skin: String,
    pub cape: Option<String>,
    pub slim: bool,
}

#[derive(Clone)]
pub struct Relay {
    base: String,
    cache: PathBuf,
}

fn valid_hash(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())
}

fn png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    let img = image::RgbaImage::from_raw(w, h, rgba.to_vec()).context("bad skin size")?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

impl Relay {
    pub fn new(base: &str, cache: PathBuf) -> Result<Self> {
        ensure!(base.starts_with("https://"), "the cosmetic relay URL must start with https://");
        Ok(Self { base: base.trim_end_matches('/').into(), cache })
    }

    pub async fn publish(&self, xuid: &str, skin: &SkinData) -> Result<Cosmetics> {
        ensure!(xuid.bytes().all(|b| b.is_ascii_digit()) && !xuid.is_empty(), "invalid XUID");
        let body = png(skin.width, skin.height, &skin.rgba)?;
        let mut c = Cosmetics { skin: sha256_hex(&body), cape: None, slim: skin.slim };
        self.put_blob(&c.skin, body).await?;
        if let Some((w, h, d)) = &skin.cape {
            let body = png(*w, *h, d)?;
            let hash = sha256_hex(&body);
            self.put_blob(&hash, body).await?;
            c.cape = Some(hash);
        }
        crate::net::http().put(format!("{}/v1/players/{xuid}", self.base)).json(&c).send().await?.error_for_status()?;
        Ok(c)
    }

    async fn put_blob(&self, hash: &str, body: Vec<u8>) -> Result<()> {
        crate::net::http().put(format!("{}/v1/blobs/{hash}", self.base)).body(body).send().await?.error_for_status()?;
        Ok(())
    }

    pub async fn query(&self, xuids: &[String]) -> Result<HashMap<String, Cosmetics>> {
        #[derive(Deserialize)]
        struct Reply {
            players: HashMap<String, Cosmetics>,
        }
        let r: Reply = crate::net::http()
            .post(format!("{}/v1/players/query", self.base))
            .json(&serde_json::json!({ "xuids": xuids }))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(r.players)
    }

    async fn blob(&self, hash: &str) -> Result<image::RgbaImage> {
        ensure!(valid_hash(hash), "invalid hash from relay");
        let file = self.cache.join(format!("{hash}.png"));
        let bytes = match std::fs::read(&file) {
            Ok(b) if sha256_hex(&b).eq_ignore_ascii_case(hash) => b,
            _ => {
                let resp = crate::net::http().get(format!("{}/v1/blobs/{hash}", self.base)).send().await?.error_for_status()?;
                ensure!(resp.content_length().is_none_or(|n| n as usize <= MAX_BLOB), "cosmetic is too large");
                let b = resp.bytes().await?;
                ensure!(b.len() <= MAX_BLOB && sha256_hex(&b).eq_ignore_ascii_case(hash), "cosmetic failed verification");
                std::fs::create_dir_all(&self.cache)?;
                std::fs::write(&file, &b)?;
                b.to_vec()
            }
        };
        Ok(image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)?.to_rgba8())
    }

    pub async fn fetch(&self, c: &Cosmetics) -> Result<SkinData> {
        let s = self.blob(&c.skin).await?;
        ensure!(super::SKIN_SIZES.contains(&s.dimensions()), "relay skin has an invalid size");
        let cape = match &c.cape {
            Some(h) => {
                let i = self.blob(h).await?;
                Some((i.width(), i.height(), i.into_raw()))
            }
            None => None,
        };
        Ok(SkinData { width: s.width(), height: s.height(), rgba: s.into_raw(), slim: c.slim, cape })
    }
}
