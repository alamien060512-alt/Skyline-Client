//! Sends overrides to the client.

use super::App;
use crate::config::Profile;
use crate::module;
use crate::overrides::{Nametags, Overrides};
use mod_api::player_mod::cinnabar::extension::{
    camera, environment, gameplay, hud, input, presentation, render::Rgba,
};

/// The action the client's own freelook is bound to.
const FREELOOK: &str = "freelook";

impl App {
    /// Sends the retained overrides that changed.
    pub(super) fn apply_overrides(&mut self) {
        let refused = &self.refused;
        let wanted = Overrides::of(self.store.profile(), &|module| !refused.contains(&module));
        if wanted == self.applied {
            return;
        }
        let applied = &self.applied;
        if wanted.weather != applied.weather {
            let kinds = [
                environment::Weather::Clear,
                environment::Weather::Rain,
                environment::Weather::Thunder,
            ];
            let _ = environment::set_weather_override(wanted.weather.map(|kind| kinds[kind]));
        }
        if wanted.time != applied.time {
            let _ = environment::set_time_override(wanted.time);
        }
        if wanted.fullbright != applied.fullbright {
            let _ = environment::set_fullbright(wanted.fullbright);
        }
        if wanted.fog != applied.fog {
            use environment::FogMediums;
            let mediums = [FogMediums::AIR, FogMediums::WATER, FogMediums::LAVA]
                .into_iter()
                .zip(wanted.fog)
                .filter(|(_, removed)| *removed)
                .fold(FogMediums::empty(), |all, (medium, _)| all | medium);
            let _ = environment::set_fog_suppression(mediums);
        }
        if wanted.hidden != applied.hidden {
            use hud::VanillaElement::{Crosshair, Position, Sidebar, StatusEffects};
            let elements: Vec<_> = [Crosshair, StatusEffects, Sidebar, Position]
                .into_iter()
                .zip(wanted.hidden)
                .filter(|(_, hidden)| *hidden)
                .map(|(element, _)| element)
                .collect();
            let _ = hud::set_hidden_elements(&elements);
        }
        if wanted.hurt_tint != applied.hurt_tint {
            let tints: Vec<_> = wanted
                .hurt_tint
                .map(|color| presentation::ActorTint {
                    actors: presentation::ActorSelector::All,
                    state: presentation::TintState::Hurt,
                    body: Some(rgba(color)),
                    armor: None,
                })
                .into_iter()
                .collect();
            let _ = presentation::set_actor_tints(&tints);
        }
        if wanted.particles != applied.particles {
            let _ = environment::set_particle_density(wanted.particles);
        }
        if wanted.hide_outline != applied.hide_outline {
            let _ = environment::set_block_outline(!wanted.hide_outline);
        }
        if wanted.sky != applied.sky {
            let tint =
                wanted
                    .sky
                    .map(|[r, g, b, strength]| environment::SkyTint { r, g, b, strength });
            let _ = environment::set_sky_tint(tint);
        }
        if wanted.paperdoll != applied.paperdoll {
            let _ = presentation::set_paper_doll(wanted.paperdoll);
        }
        if wanted.tab_list != applied.tab_list {
            let style = wanted.tab_list.map(|list| presentation::PlayerListStyle {
                max_rows: list.rows,
                row_height: list.height,
                background_opacity: list.back,
                row_opacity: list.row,
                heads: list.heads,
            });
            let _ = presentation::set_player_list_style(style);
        }
        if wanted.item_pose != applied.item_pose {
            let pose = wanted
                .item_pose
                .map(|(spin, hover, flat)| presentation::ItemPose {
                    spin,
                    hover: f32::from(hover),
                    tilt: if flat { 90.0 } else { 0.0 },
                });
            let _ = presentation::set_item_pose(pose);
        }
        if wanted.nametags != applied.nametags {
            set_nametags(wanted.nametags);
        }
        if wanted.freelook != applied.freelook {
            let change = wanted
                .freelook
                .clone()
                .map_or(input::BindingChange::Reset, input::BindingChange::Assign);
            let _ = input::write_binding(FREELOOK, &change);
        }
        if wanted.reserved != applied.reserved {
            let _ = input::reserve_keys(&wanted.reserved);
        }
        if wanted.scroll != applied.scroll {
            let keys: Vec<_> = wanted.scroll.clone().into_iter().collect();
            let _ = input::reserve_scroll(&keys);
        }
        self.applied = wanted;
    }

    /// Output that lasts one frame, also behind menus.
    pub(super) fn present(&mut self) {
        if self.on(module!("no_hurt_cam")) {
            let _ = camera::set_view_tilt(Some(camera::ViewTilt {
                roll: 0.0,
                pitch: 0.0,
                suppress_hurt_shake: true,
            }));
        }
        if self.on(module!("hand")) {
            let profile = self.store.profile();
            let _ = camera::set_hand_motion(Some(camera::HandMotion {
                sway: Some(profile.number(module!("hand", "sway"))),
                bob: Some(profile.number(module!("hand", "bob"))),
                swing_speed: Some(profile.number(module!("hand", "swing"))),
            }));
        }
        self.blur();
        self.draw_world();
    }
}

fn set_nametags(nametags: Option<Nametags>) {
    let style = nametags.map(|tags| presentation::NametagStyle {
        opacity: tags.opacity,
        scale: tags.scale,
        shadow: false,
        border_width: 0.0,
        text_color: None,
        own_text_color: None,
        border_color: None,
        background_color: None,
    });
    let _ = presentation::set_nametag_style(style);
    let rules: Vec<_> = nametags
        .filter(|tags| tags.own)
        .map(|_| presentation::NametagRule {
            actors: presentation::ActorSelector::LocalPlayer,
            hud_hidden: Some(false),
            visibility: presentation::NametagVisibility::Shown,
        })
        .into_iter()
        .collect();
    let _ = presentation::set_nametag_rules(&rules);
}

/// Keeps the player's chosen sprint and sneak modes for this frame.
pub(super) fn control_modes(profile: &Profile, on: bool) {
    if on {
        let _ = gameplay::set_control_modes(Some(gameplay::ControlModes {
            toggle_sprint: profile.flag(module!("movement", "sprint")),
            toggle_sneak: profile.flag(module!("movement", "sneak")),
            always_sprint: profile.flag(module!("movement", "always")),
        }));
    }
}

pub(super) fn rgba([r, g, b, a]: [f32; 4]) -> Rgba {
    Rgba { r, g, b, a }
}
