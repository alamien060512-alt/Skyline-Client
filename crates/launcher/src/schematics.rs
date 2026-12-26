//! What the Schematics settings tab shows and asks for.

/// A press on the tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Loads the file at this place in [`Snapshot::files`].
    Load(usize),
    MoveHere,
    Rotate,
    Show(bool),
    Unload,
    Pin(bool),
    EasyPlace(bool),
}

/// One block a schematic takes, and how many of its item are carried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Material {
    pub name: String,
    pub carried: u64,
    pub needed: u64,
}

/// The placed schematic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub name: String,
    pub origin: [i32; 3],
    pub degrees: u16,
    pub visible: bool,
    /// Most needed first.
    pub materials: Vec<Material>,
}

/// The tools as they are now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Schematics are placed in a world, so nothing else is offered outside one.
    pub in_world: bool,
    pub busy: bool,
    /// Where the player's own files belong.
    pub directory: String,
    pub files: Vec<String>,
    pub placed: Option<Placed>,
    pub pinned: bool,
    pub easy_place: bool,
    /// Whether the server's safety profile lets Easy Place work.
    pub easy_place_allowed: bool,
    pub message: String,
}
