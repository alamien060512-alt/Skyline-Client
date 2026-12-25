//! Microsoft device-code sign-in screen. The flow itself (OAuth2 -> Xbox Live -> XSTS -> Minecraft
//! services -> license) runs in [`crate::net::service`].

use super::Action;
use crate::net::service::Event;
use crate::ui::theme;
use egui::RichText;

#[derive(Default)]
enum State {
    /// Looking for a saved sign-in.
    #[default]
    Starting,
    Idle(Option<String>),
    Busy(&'static str),
    Code { uri: String, code: String },
    Profile(String),
    Done(String),
}

#[derive(Default)]
pub struct SignIn {
    state: State,
}

impl SignIn {
    pub fn signed_in(&self) -> bool {
        matches!(self.state, State::Done(_))
    }

    pub fn event(&mut self, e: &Event) {
        self.state = match e {
            Event::Busy(m) => State::Busy(m),
            Event::Code { uri, code } => State::Code { uri: uri.clone(), code: code.clone() },
            Event::SignedIn { gamertag, .. } => State::Done(gamertag.clone()),
            Event::SignedOut(reason) => State::Idle(reason.clone()),
            Event::ProfileNeeded(url) => State::Profile(url.clone()),
            _ => return,
        };
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, out: &mut Vec<Action>) {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Sign in to continue").size(20.0).strong());
            ui.add_space(8.0);
            match &self.state {
                State::Starting => {
                    ui.spinner();
                }
                State::Idle(reason) => {
                    if let Some(r) = reason {
                        ui.colored_label(theme::WARN, r);
                        ui.add_space(6.0);
                    }
                    ui.label("Use the Microsoft account that owns Minecraft: Bedrock Edition. RustBedrock never sees your password.");
                    ui.add_space(12.0);
                    if theme::primary(ui, "Sign in with Microsoft").clicked() {
                        out.push(Action::SignIn);
                    }
                }
                State::Busy(m) => {
                    ui.spinner();
                    ui.label(*m);
                }
                State::Code { uri, code } => {
                    ui.label("Open this page and enter the code:");
                    ui.add_space(6.0);
                    if ui.link(RichText::new(uri).size(16.0)).clicked() {
                        out.push(Action::OpenUrl(uri.clone()));
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new(code).size(34.0).strong().monospace().color(theme::ACCENT));
                    ui.add_space(10.0);
                    if theme::primary(ui, "Copy code and open browser").clicked() {
                        out.push(Action::CopyText(code.clone()));
                        out.push(Action::OpenUrl(uri.clone()));
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Waiting for you to finish in the browser...").color(theme::DIM));
                    });
                    if ui.button("Cancel").clicked() {
                        out.push(Action::Cancel);
                    }
                }
                State::Profile(url) => {
                    ui.label("This account has no Xbox profile yet. Create one, then sign in again.");
                    ui.add_space(8.0);
                    if theme::primary(ui, "Create Xbox profile").clicked() {
                        out.push(Action::OpenUrl(url.clone()));
                    }
                    if ui.button("I'm done, sign in").clicked() {
                        out.push(Action::SignIn);
                    }
                }
                State::Done(name) => {
                    ui.label(format!("Welcome, {name}!"));
                }
            }
        });
    }
}
