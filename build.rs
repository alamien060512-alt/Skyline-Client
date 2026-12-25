//! Prepares the app icon for every target: an embedded PNG, a Windows `.ico` resource and Android
//! launcher mipmaps.

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage, imageops::FilterType};
use std::path::{Path, PathBuf};

/// Used only when the repository icon is missing, so builds never fail over artwork.
fn fallback() -> DynamicImage {
    DynamicImage::ImageRgba8(RgbaImage::from_fn(512, 512, |x, y| {
        let (dx, dy) = (x as f32 - 256.0, y as f32 - 256.0);
        if dx.abs() / 220.0 + dy.abs() / 240.0 > 1.0 {
            Rgba([10, 12, 18, 255])
        } else if dx < 0.0 {
            Rgba([255, 130, 20, 255])
        } else {
            Rgba([0, 200, 255, 255])
        }
    }))
}

/// Only rewrites changed files so Gradle and Cargo stay incremental.
fn save(img: &DynamicImage, path: &Path) {
    let mut bytes = std::io::Cursor::new(Vec::new());
    img.write_to(&mut bytes, ImageFormat::Png).expect("encode icon");
    let bytes = bytes.into_inner();
    if std::fs::read(path).ok().as_deref() != Some(&bytes) {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).expect("create icon folder");
        }
        std::fs::write(path, bytes).expect("write icon");
    }
}

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    println!("cargo::rerun-if-changed=build.rs");
    // The repository ships `Icon.png`; `icon.png` is accepted for case-sensitive checkouts.
    let source = ["icon.png", "Icon.png"].iter().map(|n| root.join(n)).find(|p| p.is_file());
    let icon = match &source {
        Some(p) => {
            println!("cargo::rerun-if-changed={}", p.display());
            image::open(p).unwrap_or_else(|e| {
                println!("cargo::warning={} is unreadable ({e}); using a generated icon", p.display());
                fallback()
            })
        }
        None => {
            println!("cargo::warning=icon.png not found; using a generated icon");
            fallback()
        }
    };
    let sized = |n: u32| icon.resize_exact(n, n, FilterType::Lanczos3);
    save(&sized(256), &out.join("icon256.png"));

    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => {
            let ico = out.join("icon.ico");
            let frames: Vec<_> = [16u32, 24, 32, 48, 64, 128, 256]
                .iter()
                .map(|n| image::codecs::ico::IcoFrame::as_png(sized(*n).to_rgba8().as_raw(), *n, *n, image::ExtendedColorType::Rgba8).expect("icon frame"))
                .collect();
            image::codecs::ico::IcoEncoder::new(std::fs::File::create(&ico).expect("create icon.ico")).encode_images(&frames).expect("encode icon.ico");
            let mut res = winresource::WindowsResource::new();
            res.set_icon(ico.to_str().expect("utf-8 path"));
            res.set("ProductName", "RustBedrock").set("FileDescription", "RustBedrock");
            res.compile().expect("embed Windows resources");
        }
        Ok("android") => {
            let base = root.join("android/app/src/main/res");
            for (d, n) in [("mdpi", 48u32), ("hdpi", 72), ("xhdpi", 96), ("xxhdpi", 144), ("xxxhdpi", 192)] {
                let dir = base.join(format!("mipmap-{d}"));
                save(&sized(n), &dir.join("ic_launcher.png"));
                // Adaptive layers are 108/48 of the legacy size; the artwork already has margins.
                save(&sized(n * 108 / 48), &dir.join("ic_launcher_foreground.png"));
            }
        }
        _ => {}
    }
}
