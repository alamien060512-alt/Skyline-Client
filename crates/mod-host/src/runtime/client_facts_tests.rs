use super::*;
use crate::ModGrants;
use crate::runtime::State;
use crate::runtime::cinnabar::extension::{
    environment::{Host as _, SkyTint},
    gameplay::Host as _,
    player_state::Host as _,
};

fn state(grants: ModGrants) -> State {
    let mut state = State::new(grants, String::new(), Default::default());
    state.snapshot = Some(crate::GameplaySnapshot {
        session: 1,
        dimension: 0,
        eye: crate::GameplayVector3 {
            x: 0.0,
            y: 64.0,
            z: 0.0,
        },
        yaw: 0.0,
        pitch: 0.0,
        attack_held: false,
        frame_seconds: 0.05,
    });
    state
}

#[test]
fn memory_and_biome_need_the_player_state_grant() {
    let facts = ClientFacts {
        memory: Some(ClientMemory { used: 1, total: 2 }),
        biome: Some("minecraft:plains".into()),
    };
    let mut state = state(ModGrants::default());
    state.player_state.client = facts;
    assert!(state.read_memory().unwrap().is_err());
    assert!(state.read_biome().unwrap().is_err());
    state.grants.player_state = true;
    let memory = state.read_memory().unwrap().unwrap().unwrap();
    assert_eq!((memory.used, memory.total), (1, 2));
    assert_eq!(
        state.read_biome().unwrap().unwrap().as_deref(),
        Some("minecraft:plains")
    );
}

#[test]
fn view_changes_are_bounded_staged_and_retained() {
    let mut denied = state(ModGrants::default());
    assert!(denied.set_particle_density(Some(2.0)).unwrap().is_err());
    assert!(denied.set_block_outline(false).unwrap().is_err());

    let mut state = state(ModGrants {
        environment: true,
        ..Default::default()
    });
    for bad in [-0.1, mod_api::MAX_PARTICLE_DENSITY + 0.1, f32::NAN] {
        assert!(state.set_particle_density(Some(bad)).unwrap().is_err());
    }
    state.set_particle_density(Some(2.0)).unwrap().unwrap();
    state.set_block_outline(false).unwrap().unwrap();
    assert_eq!(state.environment.view, ViewChanges::default());
    state.environment.commit();
    let changed = ViewChanges {
        particle_density: Some(2.0),
        hide_block_outline: true,
        sky_tint: None,
    };
    assert_eq!(state.environment.view, changed);
    state.environment.begin_frame();
    state.set_particle_density(None).unwrap().unwrap();
    state.environment.commit();
    assert_eq!(
        state.environment.view,
        ViewChanges {
            particle_density: None,
            ..changed
        },
        "one change keeps the other"
    );
}

#[test]
fn a_sky_tint_is_granted_bounded_and_retained() {
    let tint = |strength| {
        Some(SkyTint {
            r: 1.0,
            g: 0.5,
            b: 0.0,
            strength,
        })
    };
    let mut denied = state(ModGrants::default());
    assert!(denied.set_sky_tint(tint(0.25)).unwrap().is_err());
    let mut state = state(ModGrants {
        environment: true,
        ..Default::default()
    });
    assert!(state.set_sky_tint(tint(1.1)).unwrap().is_err());
    assert!(state.set_sky_tint(tint(f32::NAN)).unwrap().is_err());
    state.set_sky_tint(tint(0.25)).unwrap().unwrap();
    state.environment.commit();
    assert_eq!(state.environment.view.sky_tint, Some([1.0, 0.5, 0.0, 0.25]));
}

#[test]
fn server_delivered_parts_cannot_change_the_view() {
    let mut state = state(ModGrants {
        environment: true,
        ..Default::default()
    });
    state.presentation_epoch = Some(1);
    assert!(state.set_particle_density(None).unwrap().is_err());
    assert!(state.set_block_outline(true).unwrap().is_err());
}

#[test]
fn the_earliest_density_and_tint_and_any_hidden_outline_apply() {
    let first = |scale, tint| ViewChanges {
        particle_density: Some(scale),
        hide_block_outline: false,
        sky_tint: tint,
    };
    let hidden = ViewChanges {
        hide_block_outline: true,
        ..Default::default()
    };
    let (red, blue) = (Some([1.0, 0.0, 0.0, 1.0]), Some([0.0, 0.0, 1.0, 1.0]));
    assert_eq!(
        hidden.or(first(2.0, red)).or(first(3.0, blue)),
        ViewChanges {
            particle_density: Some(2.0),
            hide_block_outline: true,
            sky_tint: red,
        }
    );
}

#[test]
fn chat_needs_its_grant_a_frame_and_plain_text() {
    let mut denied = state(ModGrants::default());
    assert!(denied.send_chat("gg".into()).unwrap().is_err());

    let mut state = state(ModGrants {
        chat: true,
        ..Default::default()
    });
    let long = "a".repeat(mod_api::MAX_SENT_CHAT_BYTES + 1);
    for bad in ["", "  ", "/kill", "  /kill", "a\nb", long.as_str()] {
        assert!(state.send_chat(bad.into()).unwrap().is_err(), "{bad:?}");
    }
    state.send_chat("gg".into()).unwrap().unwrap();
    state.world.commit();
    assert_eq!(state.world.chat, ["gg"]);
    state.world.begin_frame();
    assert!(state.world.chat.is_empty());
    state.snapshot = None;
    assert!(state.send_chat("gg".into()).unwrap().is_err());
}

#[test]
fn chat_and_commands_share_their_limits() {
    let mut state = state(ModGrants {
        chat: true,
        commands: vec!["tip".into()],
        ..Default::default()
    });
    for index in 0..mod_api::MAX_COMMANDS_PER_FRAME {
        let sent = if index % 2 == 0 {
            state.send_chat("gg".into())
        } else {
            state.request_command("/tip all".into())
        };
        sent.unwrap().unwrap();
    }
    assert!(state.send_chat("gg".into()).is_err());

    state.world.begin_frame();
    let mut sent = 0;
    for _ in 0..mod_api::MAX_COMMANDS_PER_SECOND * 2 {
        sent += usize::from(state.send_chat("gg".into()).unwrap().is_ok());
        state.world.commit();
        state.world.begin_frame();
    }
    assert_eq!(sent, mod_api::MAX_COMMANDS_PER_SECOND);
}
