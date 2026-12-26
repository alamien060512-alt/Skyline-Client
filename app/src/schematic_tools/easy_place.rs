//! Easy Place: a press that would fill a missing schematic cell first selects the hotbar slot
//! holding its block, as if the player had pressed the number key. It places nothing itself.

use bevy::{ecs::system::SystemParam, prelude::*};
use client_interaction::movement::PhysicsCollisionRegistries;
use client_shell::{menu::MenuRuntime, ui_resources::UiRuntimeResource};
use client_state::PlayerRuntime;
use gameplay::mining::{
    creative_reach, hand_interaction_selection, protocol_input_mode, survival_reach,
};
use session_world::{ClientWorld, interaction_authority::observe_block_ray};

use super::{Blocks, SchematicTools, WorldBlocks, items};
use crate::ordered_interactions::CapturedContext;

#[derive(SystemParam)]
pub(crate) struct EasyPlace<'w> {
    client_world: Res<'w, ClientWorld>,
    collisions: Res<'w, PhysicsCollisionRegistries>,
    player: Res<'w, PlayerRuntime>,
    ui: Res<'w, UiRuntimeResource>,
    menu: Option<Res<'w, MenuRuntime>>,
    tools: Option<ResMut<'w, SchematicTools>>,
}

/// The slot to select before the press at `context`; `None` leaves the press alone.
pub(crate) fn slot(In(context): In<CapturedContext>, world: EasyPlace) -> Option<u8> {
    let EasyPlace {
        client_world,
        collisions,
        player,
        ui,
        menu,
        tools,
    } = world;
    let mut tools = tools.filter(|tools| tools.easy_place)?;
    if !menu.is_some_and(|menu| menu.safety().allows_easy_place()) {
        return None;
    }
    let game_mode = player.facts.player_game_mode();
    let mode = protocol_input_mode(context.mode);
    let reach = if game_mode == Some(protocol::PlayerGameMode::Creative) {
        creative_reach(mode)
    } else {
        survival_reach(mode)
    };
    let hit = observe_block_ray(
        &context.origin,
        &ui,
        &client_world,
        &collisions,
        hand_interaction_selection(&player)?,
        game_mode,
        (
            mode,
            reach,
            context.identity,
            simulation_clock::identity::PositionAuthorityGeneration::new(0),
        ),
    )
    .ok()??;
    let stream = client_world.stream()?;
    let tools = &mut *tools;
    let loaded = tools.loaded.as_ref().filter(|loaded| loaded.visible)?;
    let cell = beside(hit.target.position, hit.target.face)?;
    let wanted = loaded
        .placed
        .block(cell)
        .filter(|_| loaded.layers.shows(cell[1]))?;
    let mut blocks = WorldBlocks {
        stream,
        collisions: &collisions,
        states: &mut tools.states,
    };
    if schematics::compare(wanted, blocks.block(cell)?) != Some(schematics::CellStatus::Missing) {
        return None;
    }
    let ledger = player.inventory.ledger();
    items::hotbar_slot(wanted.name(), player.selected_hotbar_slot()?, |slot| {
        items::java_block(stream, &collisions, ledger.displayed_stack(slot)?)
    })
}

/// The cell next to `block` across `face`, in Bedrock's order: down, up, north, south, west, east.
fn beside(block: [i32; 3], face: u8) -> Option<[i32; 3]> {
    let (axis, step) = match face {
        0 => (1, -1),
        1 => (1, 1),
        2 => (2, -1),
        3 => (2, 1),
        4 => (0, -1),
        5 => (0, 1),
        _ => return None,
    };
    let mut cell = block;
    cell[axis] = cell[axis].checked_add(step)?;
    Some(cell)
}

#[cfg(test)]
mod tests {
    use super::beside;

    #[test]
    fn the_cell_beside_a_face_is_the_one_a_press_fills() {
        assert_eq!(beside([1, 2, 3], 1), Some([1, 3, 3]));
        assert_eq!(beside([1, 2, 3], 2), Some([1, 2, 2]));
        assert_eq!(beside([1, 2, 3], 5), Some([2, 2, 3]));
        assert_eq!(beside([i32::MIN, 2, 3], 4), None);
        assert_eq!(beside([1, 2, 3], 6), None);
    }
}
