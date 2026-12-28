//! Schematic holograms, controlled from the Schematics settings tab or with `.schem` chat lines
//! that never leave the client.

mod command;
pub(crate) mod easy_place;
mod files;
mod ghosts;
mod hologram;
mod items;
mod menu;

use std::{path::PathBuf, sync::Arc};

use bevy::{prelude::*, time::Real};
use chunk_pipeline::WorldStream;
use client_interaction::movement::PhysicsCollisionRegistries;
use client_presentation::{dropped_items::GhostBlocks, local_player::LocalPlayerFrameCarrier};
use client_shell::menu::MenuRuntime;
use client_shell::ui_resources::{UiPresentationResource, UiRuntimeResource};
use client_state::ClientFrameSet;
use command::Command;
use crossbeam_channel::{Receiver, TryRecvError};
use hologram::{Blocks, Hologram, JavaStates};
use schematics::{BlockState, LayerFilter, Placed, Placement, Region, Schematic};
use session_scope::{SessionScopeExt, SessionScoped};
use session_world::ClientWorld;
use world::{SUB_CHUNK_SIDE, SubChunkKey};

use crate::world_overlay::{Layer, OverlayWriter};

/// Most blocks one save reads, since it reads them in a single frame.
const MAX_SAVED_BLOCKS: u64 = 1 << 18;
const MAX_LISTED: usize = 20;

/// A finished background file task.
enum Finished {
    Loaded(anyhow::Result<Schematic>),
    Saved(anyhow::Result<PathBuf>),
}

struct Loaded {
    placed: Placed,
    layers: LayerFilter,
    visible: bool,
    materials: Vec<schematics::MaterialCount>,
}

/// The loaded schematic and pending commands. A new session starts without either.
#[derive(Resource)]
pub(crate) struct SchematicTools {
    directory: PathBuf,
    commands: Vec<String>,
    task: Option<Receiver<Finished>>,
    loaded: Option<Loaded>,
    dimension: Option<i32>,
    hologram: Hologram,
    states: JavaStates,
    corners: [Option<[i32; 3]>; 2],
    pinned: bool,
    easy_place: bool,
    /// When the pinned list was last published; `None` while none is.
    pinned_at: Option<std::time::Duration>,
    panel: menu::Panel,
    ghost_states: ghosts::Registry,
}

/// How often the pinned list counts the carried items again.
const PINNED_REFRESH: std::time::Duration = std::time::Duration::from_millis(500);

impl SessionScoped for SchematicTools {
    fn next_session(&mut self) -> Self {
        let mut next = Self::new(self.directory.clone());
        // The player's own choice, not something the session owns.
        next.easy_place = self.easy_place;
        next
    }
}

impl SchematicTools {
    fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            commands: Vec::new(),
            task: None,
            loaded: None,
            dimension: None,
            hologram: Hologram::default(),
            states: JavaStates::default(),
            corners: [None; 2],
            pinned: false,
            easy_place: false,
            pinned_at: None,
            panel: menu::Panel::default(),
            ghost_states: ghosts::Registry::default(),
        }
    }

    /// Takes a chat line meant for this client; `false` leaves it to be sent.
    pub(crate) fn take_command(&mut self, line: &str) -> bool {
        let Some(arguments) = command::arguments(line) else {
            return false;
        };
        self.commands.push(arguments.to_owned());
        true
    }

    /// Every folder searched: the client's own, then `schematics` in each Minecraft install.
    fn directories(&self) -> Vec<PathBuf> {
        std::iter::once(self.directory.clone())
            .chain(
                launcher_host::minecraft_import::game_data_roots()
                    .into_iter()
                    .map(|root| root.join("schematics")),
            )
            .collect()
    }

    fn start(&mut self, task: impl FnOnce() -> Finished + Send + 'static) {
        let (sender, receiver) = crossbeam_channel::bounded(1);
        // A session that ends first drops the receiver, and the result with it.
        std::thread::spawn(move || {
            let _ = sender.send(task());
        });
        self.task = Some(receiver);
    }

    fn place(&mut self, change: impl FnOnce(&mut Placement)) -> String {
        let Some(loaded) = &mut self.loaded else {
            return "No schematic is loaded".to_owned();
        };
        let mut placement = loaded.placed.placement();
        change(&mut placement);
        loaded.placed = Placed::new(Arc::clone(loaded.placed.schematic()), placement);
        self.hologram = Hologram::default();
        let [x, y, z] = placement.origin;
        format!(
            "Schematic at {x} {y} {z}, turned {} degrees",
            placement.rotation.degrees()
        )
    }

    /// Runs one command and returns the lines to show.
    fn run(
        &mut self,
        text: &str,
        feet: [i32; 3],
        blocks: &mut impl FnMut(&mut JavaStates, [i32; 3]) -> Option<BlockState>,
    ) -> Vec<String> {
        match command::parse(text) {
            Some(command) => self.apply(command, feet, blocks),
            None => vec![format!("Unknown command: .schem {text}. Try .schem help")],
        }
    }

    /// Carries a command out and returns the lines to show.
    fn apply(
        &mut self,
        command: Command,
        feet: [i32; 3],
        blocks: &mut impl FnMut(&mut JavaStates, [i32; 3]) -> Option<BlockState>,
    ) -> Vec<String> {
        let one = |line: String| vec![line];
        match command {
            Command::Help => command::HELP.map(str::to_owned).into(),
            Command::List => self.list(),
            Command::Load(_) | Command::Save(_) if self.task.is_some() => {
                one("Still working on the last file".to_owned())
            }
            Command::Load(name) => {
                let directories = self.directories();
                let line = format!("Loading {name}");
                self.start(move || Finished::Loaded(files::load(&directories, &name)));
                one(line)
            }
            Command::Move(position) => {
                one(self.place(|placement| placement.origin = position.unwrap_or(feet)))
            }
            Command::Rotate => {
                one(self.place(|placement| placement.rotation = placement.rotation.next()))
            }
            Command::Layer(layers) => one(match &mut self.loaded {
                Some(loaded) => {
                    loaded.layers = layers;
                    "Layers changed".to_owned()
                }
                None => "No schematic is loaded".to_owned(),
            }),
            Command::Show(visible) => one(match &mut self.loaded {
                Some(loaded) => {
                    loaded.visible = visible;
                    if visible {
                        "Schematic shown"
                    } else {
                        "Schematic hidden"
                    }
                    .to_owned()
                }
                None => "No schematic is loaded".to_owned(),
            }),
            Command::Unload => {
                self.loaded = None;
                self.hologram = Hologram::default();
                one("Schematic unloaded".to_owned())
            }
            Command::Status => self.status(),
            Command::Materials => self.materials(),
            Command::Pin(pinned) => {
                self.pinned = pinned;
                one(if pinned {
                    "Material list pinned"
                } else {
                    "Material list unpinned"
                }
                .to_owned())
            }
            Command::EasyPlace(on) => {
                self.easy_place = on;
                one(if on {
                    "Easy Place is on, except on servers set to Strict"
                } else {
                    "Easy Place is off"
                }
                .to_owned())
            }
            Command::Corner(index, position) => {
                let position = position.unwrap_or(feet);
                self.corners[index] = Some(position);
                let [x, y, z] = position;
                one(format!("Corner {} is {x} {y} {z}", index + 1))
            }
            Command::Save(name) => one(match self.capture(&name, blocks) {
                Ok(schematic) => {
                    let directory = self.directory.clone();
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |elapsed| elapsed.as_millis() as i64);
                    self.start(move || Finished::Saved(files::save(&directory, &schematic, now)));
                    format!("Saving {name}")
                }
                Err(message) => message,
            }),
        }
    }

    fn list(&self) -> Vec<String> {
        let files = files::list(&self.directories());
        if files.is_empty() {
            return vec![format!(
                "No schematics. Put .litematic or .schem files in {}",
                self.directory.display()
            )];
        }
        let mut lines: Vec<_> = files
            .iter()
            .take(MAX_LISTED)
            .filter_map(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
            .collect();
        if files.len() > MAX_LISTED {
            lines.push(format!("and {} more", files.len() - MAX_LISTED));
        }
        lines
    }

    fn status(&self) -> Vec<String> {
        use schematics::CellStatus::{Correct, Missing, Obstructing, WrongBlock, WrongState};
        if self.loaded.is_none() {
            return vec!["No schematic is loaded".to_owned()];
        }
        let counts = self.hologram.counts();
        let count = |status| counts.get(&status).copied().unwrap_or(0);
        vec![format!(
            "Near you: {} missing, {} wrong, {} turned wrong, {} in the way, {} done",
            count(Missing),
            count(WrongBlock),
            count(WrongState),
            count(Obstructing),
            count(Correct)
        )]
    }

    fn materials(&self) -> Vec<String> {
        let Some(loaded) = &self.loaded else {
            return vec!["No schematic is loaded".to_owned()];
        };
        let materials = &loaded.materials;
        let mut lines: Vec<_> = materials
            .iter()
            .take(MAX_LISTED)
            .map(|material| {
                let name = material.block.trim_start_matches("minecraft:");
                format!("{} x {name}", material.count)
            })
            .collect();
        if materials.len() > MAX_LISTED {
            lines.push(format!("and {} more", materials.len() - MAX_LISTED));
        }
        lines
    }

    /// Copies the picked area out of the loaded world.
    fn capture(
        &mut self,
        name: &str,
        blocks: &mut impl FnMut(&mut JavaStates, [i32; 3]) -> Option<BlockState>,
    ) -> Result<Schematic, String> {
        if !files::valid_name(name) {
            return Err("Use letters, digits, spaces, - and _ in the name".to_owned());
        }
        let [Some(a), Some(b)] = self.corners else {
            return Err("Pick both corners first with .schem pos1 and .schem pos2".to_owned());
        };
        let low: [i32; 3] = std::array::from_fn(|axis| a[axis].min(b[axis]));
        let size: [u32; 3] =
            std::array::from_fn(|axis| a[axis].abs_diff(b[axis]).saturating_add(1));
        if size
            .iter()
            .try_fold(1_u64, |total, side| total.checked_mul(u64::from(*side)))
            .is_none_or(|total| total > MAX_SAVED_BLOCKS)
        {
            return Err(format!(
                "The area holds more than {MAX_SAVED_BLOCKS} blocks"
            ));
        }
        let mut palette: Vec<BlockState> = Vec::new();
        let mut indices = std::collections::HashMap::new();
        let mut cells = Vec::new();
        for y in 0..size[1] as i32 {
            for z in 0..size[2] as i32 {
                for x in 0..size[0] as i32 {
                    let state = blocks(&mut self.states, [low[0] + x, low[1] + y, low[2] + z])
                        .ok_or("Part of the area is not loaded; move closer")?;
                    let index = *indices.entry(state).or_insert_with_key(|state| {
                        palette.push(state.clone());
                        palette.len() as u32 - 1
                    });
                    cells.push(index);
                }
            }
        }
        let region = Region::new(name.to_owned(), [0; 3], size, palette, cells)
            .map_err(|error| error.to_string())?;
        Ok(Schematic {
            name: name.to_owned(),
            author: String::new(),
            description: String::new(),
            regions: vec![region],
        })
    }

    /// Adopts a finished file task and returns the line to show.
    fn finish_task(&mut self, feet: [i32; 3]) -> Option<String> {
        let finished = match self.task.as_ref()?.try_recv() {
            Ok(finished) => finished,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                self.task = None;
                return Some("The schematic task stopped unexpectedly".to_owned());
            }
        };
        self.task = None;
        Some(match finished {
            Finished::Loaded(Ok(schematic)) => {
                let size = schematic.bounds().map_or([0; 3], |(_, size)| size);
                let line = format!(
                    "Loaded {} ({} x {} x {}) at your feet",
                    schematic.name, size[0], size[1], size[2]
                );
                self.hologram = Hologram::default();
                self.loaded = Some(Loaded {
                    materials: schematics::materials(&schematic),
                    placed: Placed::new(
                        Arc::new(schematic),
                        Placement {
                            origin: feet,
                            ..Default::default()
                        },
                    ),
                    layers: LayerFilter::All,
                    visible: true,
                });
                line
            }
            Finished::Saved(Ok(path)) => format!("Saved {}", path.display()),
            Finished::Loaded(Err(error)) => format!("Cannot load the schematic: {error:#}"),
            Finished::Saved(Err(error)) => format!("Cannot save the schematic: {error:#}"),
        })
    }
}

/// Java states of the loaded world.
struct WorldBlocks<'a> {
    stream: &'a WorldStream,
    collisions: &'a PhysicsCollisionRegistries,
    states: &'a mut JavaStates,
}

impl Blocks for WorldBlocks<'_> {
    fn block(&mut self, position: [i32; 3]) -> Option<&BlockState> {
        let side = SUB_CHUNK_SIDE as i32;
        let [x, y, z] = position.map(|axis| axis.div_euclid(side));
        let key = SubChunkKey::new(self.stream.current_dimension(), x, y, z);
        let store = self.stream.collision_store();
        if !store.is_sub_chunk_loaded(key) {
            return None;
        }
        let [x, y, z] = position.map(|axis| axis.rem_euclid(side) as u8);
        let id = store
            .sub_chunk_ref(key)
            .and_then(|blocks| blocks.runtime_id(0, x, y, z))
            .unwrap_or_else(|| self.stream.air_block_id());
        let (stream, collisions) = (self.stream, self.collisions);
        Some(self.states.get(id, || {
            if id == stream.air_block_id() {
                BlockState::air()
            } else {
                java_state(collisions, stream.network_id_mode(), id)
            }
        }))
    }
}

/// The Java state of a vanilla block; a block without one keeps its Bedrock name.
fn java_state(
    collisions: &PhysicsCollisionRegistries,
    mode: assets::NetworkIdMode,
    id: u32,
) -> BlockState {
    collisions
        .vanilla_sequential_id(mode, id)
        .and_then(assets::facts::java_block_state)
        .map_or_else(
            || {
                let name = collisions.block_identifier(mode, id);
                BlockState::new(
                    name.unwrap_or(assets::facts::RESERVED_BLOCK_NAME),
                    [("", ""); 0],
                )
            },
            |state| BlockState::new(state.name(), state.properties()),
        )
}

/// Installs the tools; `directory` holds the player's own schematics.
pub(crate) fn configure(app: &mut App, directory: PathBuf) {
    app.init_resource::<GhostBlocks>();
    app.insert_session_resource(SchematicTools::new(directory))
        .add_systems(
            Update,
            drive
                .after(crate::ui_runtime::outbound::flush_chat_network)
                .before(ClientFrameSet::UiPublication),
        );
}

/// Runs queued commands, then advances and publishes the hologram.
fn drive(
    time: Res<Time<Real>>,
    client_world: Res<ClientWorld>,
    frame: Res<LocalPlayerFrameCarrier>,
    collisions: Option<Res<PhysicsCollisionRegistries>>,
    mut tools: ResMut<SchematicTools>,
    mut ui: ResMut<UiRuntimeResource>,
    mut overlay: OverlayWriter,
    player_runtime: Res<client_state::PlayerRuntime>,
    debug: Option<Res<crate::hud_tools::debug_overlay::DebugOverlayState>>,
    mut presentation: ResMut<UiPresentationResource>,
    mut runtime_menu: ResMut<MenuRuntime>,
    mut ghosts: ResMut<GhostBlocks>,
) {
    let tools = &mut *tools;
    let (Some(stream), Some(collisions), Some(player)) = (
        client_world.stream(),
        collisions.as_deref(),
        frame.snapshot(),
    ) else {
        overlay.set(Layer::Schematic, Arc::default());
        tools.ghost_states.publish(&mut ghosts, &Arc::default());
        menu::publish(&mut runtime_menu, Default::default());
        return;
    };
    let feet = player.feet().to_array().map(|axis| axis.floor() as i32);
    if tools.dimension.replace(stream.current_dimension()) != Some(stream.current_dimension()) {
        // The same coordinates in another dimension are another place.
        tools.loaded = None;
        tools.corners = [None; 2];
        tools.hologram = Hologram::default();
    }
    let mut lines = Vec::new();
    lines.extend(tools.finish_task(feet));
    tools.panel.report(&lines);
    let mut blocks = |states: &mut JavaStates, position| {
        let mut world = WorldBlocks {
            stream,
            collisions,
            states,
        };
        world.block(position).cloned()
    };
    for text in std::mem::take(&mut tools.commands) {
        lines.extend(tools.run(&text, feet, &mut blocks));
    }
    if !runtime_menu.content.schematic_actions.is_empty() {
        let shown = Arc::clone(&runtime_menu.content.schematics);
        for action in std::mem::take(&mut runtime_menu.content.schematic_actions) {
            if let Some(command) = menu::command(action, &shown) {
                let answer = tools.apply(command, feet, &mut blocks);
                tools.panel.report(&answer);
            }
        }
    }
    if tools.panel.is_due(&runtime_menu, time.elapsed()) {
        let carried = items::carried(stream, collisions, &player_runtime);
        let snapshot = menu::snapshot(tools, &carried, runtime_menu.safety());
        menu::publish(&mut runtime_menu, snapshot);
    }
    if !lines.is_empty() {
        let now = u64::try_from(time.elapsed().as_millis()).unwrap_or(u64::MAX);
        for line in lines {
            ui.push_local_chat_line(Arc::from(line), now);
        }
    }
    let vertices = match &tools.loaded {
        Some(loaded) if loaded.visible => tools.hologram.advance(
            &loaded.placed,
            loaded.layers,
            feet,
            &mut WorldBlocks {
                stream,
                collisions,
                states: &mut tools.states,
            },
        ),
        _ => Arc::default(),
    };
    overlay.set(Layer::Schematic, vertices);
    let shown = tools.loaded.as_ref().is_some_and(|loaded| loaded.visible);
    let cells = shown.then(|| Arc::clone(tools.hologram.ghosts()));
    tools
        .ghost_states
        .publish(&mut ghosts, &cells.unwrap_or_default());
    // F3 draws in the same place and goes first.
    if debug.is_some_and(|debug| debug.is_visible()) {
        tools.pinned_at = None;
        return;
    }
    let now = time.elapsed();
    let list = tools.loaded.as_ref().filter(|_| tools.pinned);
    if match (tools.pinned_at, list) {
        (None, None) => true,
        (Some(at), Some(_)) => now.saturating_sub(at) < PINNED_REFRESH,
        _ => false,
    } {
        return;
    }
    let mut lines = list.map(|loaded| {
        items::pinned(
            &loaded.placed.schematic().name,
            &loaded.materials,
            &items::carried(stream, collisions, &player_runtime),
        )
    });
    tools.pinned_at = lines.is_some().then_some(now);
    if presentation
        .bypass_change_detection()
        .swap_debug_lines(&mut lines)
    {
        presentation.set_changed();
    }
}

#[cfg(test)]
mod tests;
