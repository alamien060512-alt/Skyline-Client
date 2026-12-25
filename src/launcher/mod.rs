//! The gatekeeper shown before anything else: account sign-in on desktop, the official-game check
//! on Android. The game cannot be reached until it passes.
pub mod android_verify;
pub mod windows_auth;

use crate::net::service::Event;
use crate::ui::theme;

pub enum Gate {
    Account(windows_auth::SignIn),
    Installed(android_verify::Check),
}

#[derive(Debug, PartialEq)]
pub enum Action {
    SignIn,
    Cancel,
    OpenUrl(String),
    CopyText(String),
}

pub struct Launcher {
    gate: Gate,
    passed: bool,
}

impl Launcher {
    pub fn for_platform() -> Self {
        let gate = if cfg!(target_os = "android") { Gate::Installed(android_verify::Check::run()) } else { Gate::Account(windows_auth::SignIn::default()) };
        let passed = matches!(&gate, Gate::Installed(c) if c.installed());
        Self { gate, passed }
    }

    pub fn passed(&self) -> bool {
        self.passed
    }

    pub fn event(&mut self, e: &Event) {
        if let Gate::Account(s) = &mut self.gate {
            s.event(e);
            self.passed = s.signed_in();
        }
    }

    /// Android re-checks when the user returns from the Play Store.
    pub fn resumed(&mut self) {
        if let Gate::Installed(c) = &mut self.gate {
            *c = android_verify::Check::run();
            self.passed = c.installed();
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, logo: &egui::TextureHandle) -> Vec<Action> {
        let mut out = Vec::new();
        let width = ui.available_width().min(460.0);
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.12).min(90.0));
            ui.add(egui::Image::new(logo).fit_to_exact_size(egui::vec2(120.0, 120.0)).corner_radius(24.0));
            ui.add_space(8.0);
            ui.label(egui::RichText::new("RustBedrock").size(34.0).strong().color(theme::TEXT));
            ui.label(egui::RichText::new("A Bedrock-compatible client written in Rust").color(theme::DIM));
            ui.add_space(20.0);
            theme::card().show(ui, |ui| {
                ui.set_width(width - 40.0);
                match &mut self.gate {
                    Gate::Account(s) => s.ui(ui, &mut out),
                    Gate::Installed(c) => c.ui(ui, &mut out),
                }
            });
            ui.add_space(14.0);
            ui.label(egui::RichText::new("Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.").small().color(theme::DIM));
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_locked_until_signed_in() {
        let mut l = Launcher { gate: Gate::Account(Default::default()), passed: false };
        for e in [
            Event::SignedOut(None),
            Event::Busy("x"),
            Event::Code { uri: "https://microsoft.com/link".into(), code: "ABCD".into() },
            Event::SignedOut(Some("declined".into())),
            Event::ProfileNeeded("https://x".into()),
        ] {
            l.event(&e);
            assert!(!l.passed(), "{e:?}");
        }
        l.event(&Event::SignedIn { gamertag: "Ada".into(), xuid: "1".into() });
        assert!(l.passed());
        l.event(&Event::SignedOut(None));
        assert!(!l.passed(), "signing out locks the client again");
    }
}
