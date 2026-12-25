//! The client emblem (`Icon.png`), embedded by `build.rs`.

/// 256x256 PNG prepared at build time.
pub const PNG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon256.png"));

pub fn rgba(size: u32) -> (u32, u32, Vec<u8>) {
    let img = image::load_from_memory(PNG).expect("embedded icon is valid").resize_exact(size, size, image::imageops::FilterType::Triangle).to_rgba8();
    (size, size, img.into_raw())
}

pub fn window_icon() -> Option<winit::window::Icon> {
    let (w, h, px) = rgba(64);
    winit::window::Icon::from_rgba(px, w, h).ok()
}

pub fn egui_image() -> egui::ColorImage {
    let (w, h, px) = rgba(256);
    egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px)
}
