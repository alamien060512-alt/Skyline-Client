//! Skins and capes: loading, validation, HD support and cape animation.
pub mod relay;

use crate::storage::paths::Paths;
use crate::world::events::SkinData;
use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use std::path::Path;

pub const SKIN_SIZES: [(u32, u32); 3] = [(64, 32), (64, 64), (128, 128)];

pub fn load_skin(path: &Path) -> Result<RgbaImage> {
    let img = image::open(path).with_context(|| path.display().to_string())?.to_rgba8();
    if !SKIN_SIZES.contains(&img.dimensions()) {
        bail!("skins must be 64x32, 64x64 or 128x128 (this one is {}x{})", img.width(), img.height());
    }
    Ok(upgrade(img))
}

/// Expands a legacy 64x32 skin to 64x64 by mirroring the right limbs into the left ones.
fn upgrade(img: RgbaImage) -> RgbaImage {
    if img.dimensions() != (64, 32) {
        return img;
    }
    let mut out = RgbaImage::new(64, 64);
    image::imageops::replace(&mut out, &img, 0, 0);
    for (sx, sy, dx, dy) in [(0u32, 16u32, 16u32, 48u32), (40, 16, 32, 48)] {
        // Limb layout: (u, v, w, h) of each face, mirrored horizontally; right/left faces swap.
        for (u, v, w, h, tu) in [(4, 0, 4, 4, 4), (8, 0, 4, 4, 8), (0, 4, 4, 12, 8), (4, 4, 4, 12, 4), (8, 4, 4, 12, 0), (12, 4, 4, 12, 12)] {
            for y in 0..h {
                for x in 0..w {
                    out.put_pixel(dx + tu + (w - 1 - x), dy + v + y, *img.get_pixel(sx + u + x, sy + v + y));
                }
            }
        }
    }
    out
}

pub struct Cape {
    /// 64x32 (or 2x) frames.
    pub frames: Vec<RgbaImage>,
    /// Ticks per frame.
    pub frame_time: u32,
}

/// Capes are 2:1; taller images are vertical animation strips.
pub fn load_cape(path: &Path) -> Result<Cape> {
    let img = image::open(path).with_context(|| path.display().to_string())?.to_rgba8();
    let (w, h) = img.dimensions();
    ensure!(matches!(w, 64 | 128) && h.is_multiple_of(w / 2) && h > 0, "capes must be 64x32 or 128x64 per frame (this one is {w}x{h})");
    let fh = w / 2;
    let frames = (0..h / fh).map(|i| image::imageops::crop_imm(&img, 0, i * fh, w, fh).to_image()).collect();
    Ok(Cape { frames, frame_time: 2 })
}

pub fn files(paths: &Paths, dir: &str) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(paths.dir(dir))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_ascii_lowercase().ends_with(".png"))
        .collect();
    out.sort();
    out
}

/// An original two-tone default skin.
pub fn default_skin() -> RgbaImage {
    RgbaImage::from_fn(64, 64, |x, y| {
        let c = match (x, y) {
            (40.., 0..16) | (_, 32..48) => return image::Rgba([0; 4]), // overlay layers
            (48.., 48..) | (0..16, 48..) => return image::Rgba([0; 4]),
            (8..16, 8..16) => match (x, y) {
                (9 | 10, 12) | (13 | 14, 12) => [30, 200, 240],
                (10..14, 14) => [120, 70, 50],
                _ => [224, 172, 125],
            },
            (_, 0..16) if y < 10 => [60, 42, 30],
            (_, 0..16) => [224, 172, 125],
            (0..16, 16..32) => if y > 28 { [40, 40, 44] } else { [44, 58, 92] },
            (16..40, 16..32) => if (x + y) % 9 == 0 { [255, 140, 26] } else { [38, 40, 48] },
            (40..56, 16..32) if y < 24 => [38, 40, 48],
            (32..48, 48..) if y < 56 => [38, 40, 48],
            (16..32, 48..) => if y > 60 { [40, 40, 44] } else { [44, 58, 92] },
            _ => [224, 172, 125],
        };
        image::Rgba([c[0], c[1], c[2], 255])
    })
}

/// The local player's current cosmetics.
pub fn local_skin(paths: &Paths, config: &crate::config::Config) -> SkinData {
    let img = config.skin.as_ref().and_then(|s| load_skin(&paths.dir("skins").join(s)).map_err(|e| log::warn!("skin {s}: {e:#}")).ok()).unwrap_or_else(default_skin);
    let cape = config.cape.as_ref().and_then(|c| load_cape(&paths.dir("capes").join(c)).map_err(|e| log::warn!("cape {c}: {e:#}")).ok());
    SkinData {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
        slim: config.slim_arms,
        cape: cape.and_then(|c| c.frames.into_iter().next()).map(|f| (f.width(), f.height(), f.into_raw())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_upgrade_and_validation() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.png");
        RgbaImage::from_fn(64, 32, |x, _| image::Rgba([x as u8, 0, 0, 255])).save(&p).unwrap();
        let s = load_skin(&p).unwrap();
        assert_eq!(s.dimensions(), (64, 64));
        assert_eq!(s.get_pixel(20, 52).0[0], 7); // left leg front = mirrored right leg front
        RgbaImage::new(64, 96).save(&p).unwrap();
        assert!(load_skin(&p).is_err());
        assert_eq!(load_cape(&p).unwrap().frames.len(), 3);
    }
}
