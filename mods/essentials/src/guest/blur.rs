//! Motion blur: a post effect that smears the picture along the camera's rotation.

use super::App;
use crate::module;
use crate::tracking::Turning;
use mod_api::player_mod::cinnabar::extension::{gameplay, render};

const PASS: &str = "motion-blur";

/// The pass's shader, and the rotation it last drew.
#[derive(Default)]
pub(super) struct Blur {
    turning: Turning,
    enabled: bool,
}

/// Compiles the pass, which stays off until the view turns.
pub(super) fn register() {
    let _ = render::register_pass(&render::PassSpec {
        name: PASS.into(),
        order: 0,
        source: include_str!("blur.wgsl").into(),
        depth: false,
    });
    let _ = render::update_pass(PASS, false, &[]);
}

impl App {
    pub(super) fn blur(&mut self) {
        let view = if self.on(module!("motion_blur")) {
            gameplay::read_frame().ok().flatten()
        } else {
            None
        };
        let strength = self
            .store
            .profile()
            .number(module!("motion_blur", "strength"));
        let smear = self.blur.turning.update(
            view.map(|view| ([view.yaw, view.pitch], view.frame_seconds)),
            strength,
        );
        match smear {
            Some(smear) => {
                self.blur.enabled = render::update_pass(PASS, true, &smear).is_ok();
                if !self.blur.enabled {
                    // The host drops passes with the world they were made in.
                    register();
                }
            }
            None if self.blur.enabled => {
                self.blur.enabled = render::update_pass(PASS, false, &[]).is_err();
            }
            None => {}
        }
    }
}
