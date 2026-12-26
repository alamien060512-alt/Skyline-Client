//! The built-in mod: a searchable menu, a drag-and-drop HUD editor and the modules they manage.
//!
//! Everything but [`guest`] is plain Rust, so the menu, saved settings and module rules are
//! tested on the host without a client.

pub mod config;
pub mod editor;
pub mod format;
#[cfg(target_arch = "wasm32")]
mod guest;
pub mod hud;
pub mod map;
pub mod menu;
pub mod modules;
pub mod observed;
pub mod outline;
pub mod overrides;
pub mod replies;
pub mod share;
pub mod table;
pub mod tracking;
pub mod widgets;
