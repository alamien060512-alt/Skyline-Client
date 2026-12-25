//! Requires the official Minecraft app, the same way Flarial does on Android.

use super::Action;
use crate::ui::theme;
use egui::RichText;

pub const OFFICIAL_PACKAGE: &str = "com.mojang.minecraftpe";
pub const STORE_URL: &str = "market://details?id=com.mojang.minecraftpe";

pub struct Check {
    /// `Err` when Android could not be asked; that also blocks.
    result: Result<bool, String>,
}

impl Check {
    pub fn run() -> Self {
        #[cfg(target_os = "android")]
        let result = crate::platform::is_package_installed(OFFICIAL_PACKAGE).map_err(|e| format!("{e:#}"));
        #[cfg(not(target_os = "android"))]
        let result = Err("this check only exists on Android".to_string());
        Self { result }
    }

    pub fn installed(&self) -> bool {
        self.result == Ok(true)
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, out: &mut Vec<Action>) {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Minecraft is required").size(20.0).strong());
            ui.add_space(8.0);
            match &self.result {
                Err(e) => {
                    ui.colored_label(theme::WARN, format!("Android could not be asked about installed apps: {e}"));
                }
                Ok(_) => {
                    ui.label("RustBedrock is for people who own Minecraft. Install the official game from Google Play, then come back.");
                }
            }
            ui.add_space(12.0);
            if theme::primary(ui, "Open Google Play").clicked() {
                out.push(Action::OpenUrl(STORE_URL.into()));
            }
            if ui.button("Check again").clicked() {
                *self = Self::run();
            }
        });
    }
}
