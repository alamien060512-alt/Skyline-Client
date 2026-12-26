//! What the menu shows of the schematic tools, and the presses it hands them.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use launcher::menu::{safety::SafetyProfile, settings_sections::SettingSection};
use launcher::schematics::{Action, Material, Snapshot};

use super::{Loaded, SchematicTools, command::Command, files};
use client_shell::menu::MenuRuntime;

/// How often an open tab lists the files and counts the carried items again.
const REFRESH: Duration = Duration::from_millis(500);

/// The tab's own state between frames.
#[derive(Default)]
pub(super) struct Panel {
    message: String,
    /// When the open tab was last published; `None` while it is closed.
    published: Option<Duration>,
}

impl Panel {
    /// Shows the outcome of a press or a finished file on the tab.
    pub fn report(&mut self, lines: &[String]) {
        if !lines.is_empty() {
            self.message = lines.join("\n");
            self.published = None;
        }
    }

    /// Whether the open tab is due to be published at `now`.
    pub fn is_due(&mut self, menu: &MenuRuntime, now: Duration) -> bool {
        if !menu.shows_section(SettingSection::Schematics) {
            self.published = None;
            self.message.clear();
            return false;
        }
        let due = self
            .published
            .is_none_or(|at| now.saturating_sub(at) >= REFRESH);
        if due {
            self.published = Some(now);
        }
        due
    }
}

/// The command a press stands for; `None` for a file that is no longer listed.
pub(super) fn command(action: Action, shown: &Snapshot) -> Option<Command> {
    Some(match action {
        Action::Load(index) => Command::Load(shown.files.get(index)?.clone()),
        Action::MoveHere => Command::Move(None),
        Action::Rotate => Command::Rotate,
        Action::Show(visible) => Command::Show(visible),
        Action::Unload => Command::Unload,
        Action::Pin(pinned) => Command::Pin(pinned),
        Action::EasyPlace(on) => Command::EasyPlace(on),
    })
}

/// The tools as the tab shows them.
pub(super) fn snapshot(
    tools: &SchematicTools,
    carried: &BTreeMap<String, u64>,
    safety: SafetyProfile,
) -> Snapshot {
    Snapshot {
        in_world: true,
        busy: tools.task.is_some(),
        directory: tools.directory.display().to_string(),
        files: files::list(&tools.directories())
            .iter()
            .filter_map(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
            .collect(),
        placed: tools.loaded.as_ref().map(|loaded| placed(loaded, carried)),
        pinned: tools.pinned,
        easy_place: tools.easy_place,
        easy_place_allowed: safety.allows_easy_place(),
        message: tools.panel.message.clone(),
    }
}

fn placed(loaded: &Loaded, carried: &BTreeMap<String, u64>) -> launcher::schematics::Placed {
    let placement = loaded.placed.placement();
    launcher::schematics::Placed {
        name: loaded.placed.schematic().name.clone(),
        origin: placement.origin,
        degrees: placement.rotation.degrees(),
        visible: loaded.visible,
        materials: loaded
            .materials
            .iter()
            .map(|material| Material {
                name: super::items::display_name(&material.block),
                carried: carried.get(&material.block).copied().unwrap_or(0),
                needed: material.count,
            })
            .collect(),
    }
}

/// Replaces what the menu shows, when it differs.
pub(super) fn publish(menu: &mut bevy::prelude::ResMut<MenuRuntime>, snapshot: Snapshot) {
    if *menu.content.schematics != snapshot {
        menu.content.schematics = Arc::new(snapshot);
    }
}
