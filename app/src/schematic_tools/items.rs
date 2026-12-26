//! Which Java block a carried item places, for Easy Place and the pinned material list.

use std::collections::BTreeMap;

use client_interaction::movement::PhysicsCollisionRegistries;
use client_ui::ui_runtime::presentation::DebugLines;
use protocol::NetworkItemStack;
use schematics::MaterialCount;

/// Carried slots, hotbar first.
const CARRIED_SLOTS: u8 = 36;
/// Materials the pinned list shows.
const PINNED_ROWS: usize = 14;

/// The Java id of the block `stack` places; an item that is not a block keeps its own id, which
/// doors, beds and plants share with their block.
pub(super) fn java_block(
    world: &chunk_pipeline::WorldStream,
    collisions: &PhysicsCollisionRegistries,
    stack: &NetworkItemStack,
) -> Option<String> {
    if stack.is_empty() {
        return None;
    }
    let identifier = world.authority().canonical_item_stack(stack)?.identifier?;
    Some(
        // Hashed ids use the sign bit.
        Some(stack.block_runtime_id as u32)
            .filter(|id| *id != 0)
            .map_or_else(
                || identifier.to_string(),
                |id| {
                    super::java_state(collisions, world.network_id_mode(), id)
                        .name()
                        .to_owned()
                },
            ),
    )
}

/// Carried items by the Java block they place.
pub(super) fn carried(
    world: &chunk_pipeline::WorldStream,
    collisions: &PhysicsCollisionRegistries,
    player: &client_state::PlayerRuntime,
) -> BTreeMap<String, u64> {
    let mut counts = BTreeMap::new();
    for slot in 0..CARRIED_SLOTS {
        if let Some(stack) = player.inventory.ledger().displayed_stack(slot)
            && let Some(block) = java_block(world, collisions, stack)
        {
            *counts.entry(block).or_default() += u64::from(stack.count);
        }
    }
    counts
}

/// The pinned list: what each material still takes, against what is carried.
pub(super) fn pinned(
    name: &str,
    materials: &[MaterialCount],
    carried: &BTreeMap<String, u64>,
) -> DebugLines {
    let mut right = vec![format!("Materials: {name}")];
    right.extend(materials.iter().take(PINNED_ROWS).map(|material| {
        let have = carried.get(&material.block).copied().unwrap_or(0);
        format!(
            "{} {have} / {}",
            display_name(&material.block),
            material.count
        )
    }));
    if materials.len() > PINNED_ROWS {
        right.push(format!("and {} more", materials.len() - PINNED_ROWS));
    }
    DebugLines {
        left: Vec::new(),
        right,
    }
}

/// A Java block id as words, such as `Oak Planks`.
pub(super) fn display_name(block: &str) -> String {
    let words = block.trim_start_matches("minecraft:").split('_');
    words
        .filter_map(|word| {
            let mut letters = word.chars();
            let first = letters.next()?;
            Some(first.to_uppercase().chain(letters).collect::<String>())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The hotbar slot to hold for `wanted`: `None` when the held one already places it or none does.
pub(super) fn hotbar_slot(
    wanted: &str,
    held: u8,
    mut block: impl FnMut(u8) -> Option<String>,
) -> Option<u8> {
    let mut places = |slot| block(slot).as_deref() == Some(wanted);
    if places(held) {
        return None;
    }
    (0..9).find(|slot| places(*slot))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easy_place_keeps_a_right_item_in_hand_and_finds_the_first_other() {
        let hotbar = |slot: u8| match slot {
            2 | 5 => Some("minecraft:stone".to_owned()),
            3 => Some("minecraft:dirt".to_owned()),
            _ => None,
        };
        assert_eq!(hotbar_slot("minecraft:stone", 5, hotbar), None);
        assert_eq!(hotbar_slot("minecraft:stone", 0, hotbar), Some(2));
        assert_eq!(hotbar_slot("minecraft:oak_log", 0, hotbar), None);
    }

    #[test]
    fn the_pinned_list_counts_carried_items_and_stays_short() {
        let materials: Vec<_> = (0..PINNED_ROWS + 3)
            .map(|index| MaterialCount {
                block: format!("minecraft:block_{index}"),
                count: 10,
            })
            .collect();
        let carried = BTreeMap::from([("minecraft:block_1".to_owned(), 4)]);
        let lines = pinned("House", &materials, &carried).right;
        assert_eq!(lines.len(), PINNED_ROWS + 2);
        assert_eq!(
            lines[..3],
            ["Materials: House", "Block 0 0 / 10", "Block 1 4 / 10"]
        );
        assert_eq!(lines.last().unwrap(), "and 3 more");
    }
}
