//! Vulkan renderer built on wgpu.
pub mod camera;
pub mod debug_overlay;
pub mod entity;
pub mod gpu;
pub mod lod;
pub mod mesh;
pub mod renderer;
pub mod shaderpack;
pub mod terrain;

/// Texture layer used for the water inside waterlogged blocks.
pub static WATER_LAYER: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
