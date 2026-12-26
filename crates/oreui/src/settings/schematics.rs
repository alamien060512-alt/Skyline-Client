//! The Schematics tab: files to load, the placed one's controls and its material list.

use super::super::theme::{self, BODY, TEXT, TEXT_DIMMER};
use super::super::widgets::Variant;
use super::{
    Content,
    resources::{actions, caption, note},
    services::action_row_text,
};
use launcher::menu::MenuAction;
use launcher::schematics::{Action, Placed, Snapshot};
use ui_engine::engine::screen::PaintError;

fn command(action: Action) -> MenuAction {
    MenuAction::Schematics(action)
}

pub(super) fn draw(content: &mut Content<'_, '_>) -> Result<(), PaintError> {
    let snapshot = std::sync::Arc::clone(&content.view.schematics);
    content.heading(
        "Schematics",
        "Show a saved build as a hologram and see what it takes.",
    )?;
    if !snapshot.in_world {
        return note(
            content,
            "Join a world to place a schematic.",
            theme::NEUTRAL80.fill,
        );
    }
    if !snapshot.message.is_empty() {
        note(content, &snapshot.message, theme::NEUTRAL80.fill)?;
    }
    let (place, allowed) = (snapshot.easy_place, snapshot.easy_place_allowed);
    action_row_text(
        content,
        "Easy Place",
        if allowed {
            "Holds the block the hologram wants when you place one."
        } else {
            "Turned off by this server's Strict safety profile."
        },
        if place { "Turn off" } else { "Turn on" },
        (allowed || place).then_some(command(Action::EasyPlace(!place))),
    )?;
    if let Some(placed) = &snapshot.placed {
        self::placed(content, &snapshot, placed)?;
    }
    files(content, &snapshot)
}

fn placed(
    content: &mut Content<'_, '_>,
    snapshot: &Snapshot,
    placed: &Placed,
) -> Result<(), PaintError> {
    let [x, y, z] = placed.origin;
    content.heading(
        &placed.name,
        &format!("At {x} {y} {z}, turned {} degrees", placed.degrees),
    )?;
    actions(
        content,
        &[
            (
                "Move here",
                Variant::Secondary,
                Some(command(Action::MoveHere)),
            ),
            ("Rotate", Variant::Secondary, Some(command(Action::Rotate))),
            (
                if placed.visible { "Hide" } else { "Show" },
                Variant::Secondary,
                Some(command(Action::Show(!placed.visible))),
            ),
            ("Unload", Variant::Secondary, Some(command(Action::Unload))),
        ],
    )?;
    content.y += content.canvas.r(1.2);
    action_row_text(
        content,
        "Materials",
        "Pinning keeps the list on screen while you build.",
        if snapshot.pinned { "Unpin" } else { "Pin" },
        Some(command(Action::Pin(!snapshot.pinned))),
    )?;
    content.y += content.canvas.r(0.8);
    for material in &placed.materials {
        let done = material.carried >= material.needed;
        row(
            content,
            &material.name,
            &format!("{} / {}", material.carried, material.needed),
            done,
        )?;
    }
    content.y += content.canvas.r(1.2);
    Ok(())
}

/// A name on the left and its count on the right, dimmed once enough is carried.
fn row(
    content: &mut Content<'_, '_>,
    name: &str,
    count: &str,
    done: bool,
) -> Result<(), PaintError> {
    let [left, right] = content.inset();
    let colour = if done { TEXT_DIMMER } else { TEXT };
    let width = content.canvas.measure(count, BODY)?;
    let gap = content.canvas.r(1.2);
    content.canvas.text_line(
        name,
        [left, content.y],
        (right - left - width - gap).max(1.0),
        BODY,
        colour,
    )?;
    content
        .canvas
        .text_line(count, [right - width, content.y], width + gap, BODY, colour)?;
    content.y += content.canvas.r(BODY.line + 0.4);
    Ok(())
}

fn files(content: &mut Content<'_, '_>, snapshot: &Snapshot) -> Result<(), PaintError> {
    content.heading("Your schematics", "")?;
    caption(
        content,
        &format!(
            "Put .litematic or .schem files in {}. Schematics in your Minecraft folders are listed too.",
            snapshot.directory
        ),
    )?;
    for (index, name) in snapshot.files.iter().enumerate() {
        action_row_text(
            content,
            name,
            "",
            "Load",
            (!snapshot.busy).then_some(command(Action::Load(index))),
        )?;
    }
    Ok(())
}
