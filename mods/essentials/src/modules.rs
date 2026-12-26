//! The module catalogue: names, categories, options and default HUD places.
//!
//! The menu, saved settings and HUD are all derived from [`MODULES`], so a module is added here
//! and given its behaviour where it acts.

/// A menu tab. Every module also appears under "All" and, once pinned, under "Favorites".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Hud,
    Combat,
    Visual,
    World,
    Player,
}

impl Category {
    pub const ALL: [Self; 5] = [
        Self::Hud,
        Self::Combat,
        Self::Visual,
        Self::World,
        Self::Player,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Hud => "HUD",
            Self::Combat => "Combat",
            Self::Visual => "Visual",
            Self::World => "World",
            Self::Player => "Player",
        }
    }
}

/// What one option holds, with its default and bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Toggle(bool),
    Slider {
        default: f32,
        min: f32,
        max: f32,
        step: f32,
    },
    /// An index into `names`.
    Choice {
        default: usize,
        names: &'static [&'static str],
    },
    /// A physical key named as `input.read-controls` names it.
    Key(&'static str),
    /// A press that runs once and stores nothing.
    Action,
}

/// One adjustable value of a module.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OptionSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: Kind,
}

/// The screen third a HUD widget is measured from on each axis: 0 start, 1 centre, 2 end.
pub type Anchor = [u8; 2];

/// Where a widget starts, in GUI units from its anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub anchor: Anchor,
    pub offset: [f32; 2],
}

/// One entry of the menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Module {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub category: Category,
    pub enabled: bool,
    /// Present for modules that draw a movable widget.
    pub place: Option<Place>,
    pub options: &'static [OptionSpec],
}

/// Preset colours, with their straight RGB channels.
pub const COLORS: [(&str, [f32; 3]); 10] = [
    ("White", [1.0, 1.0, 1.0]),
    ("Red", [1.0, 0.25, 0.25]),
    ("Orange", [1.0, 0.55, 0.15]),
    ("Yellow", [1.0, 0.9, 0.25]),
    ("Green", [0.3, 0.95, 0.4]),
    ("Aqua", [0.3, 0.9, 1.0]),
    ("Blue", [0.3, 0.5, 1.0]),
    ("Purple", [0.65, 0.4, 1.0]),
    ("Pink", [1.0, 0.45, 0.8]),
    ("Black", [0.0, 0.0, 0.0]),
];

/// Messages the chat module can send when a game ends and when it starts.
pub const GG: &[&str] = &["gg", "GG", "Good game!", "gg wp"];
pub const GL: &[&str] = &["gl", "GL HF", "Good luck!", "glhf everyone"];
/// The slider's end, which the client also accepts at most.
const MOST_PARTICLES: f32 = mod_api::MAX_PARTICLE_DENSITY;
const FASTEST_SPIN: f32 = mod_api::presentation::MAX_ITEM_SPIN;

/// Blocks along each side of one minimap cell.
pub const ZOOMS: [(&str, i32); 3] = [("1", 1), ("2", 2), ("4", 4)];
const ZOOM_NAMES: &[&str] = &[ZOOMS[0].0, ZOOMS[1].0, ZOOMS[2].0];

/// Rows the list of players holds in one column.
const MOST_ROWS: f32 = mod_api::presentation::MAX_PLAYER_LIST_ROWS as f32;

const COLOR_NAMES: &[&str] = &{
    let mut names = [""; COLORS.len()];
    let mut index = 0;
    while index < COLORS.len() {
        names[index] = COLORS[index].0;
        index += 1;
    }
    names
};

const fn toggle(id: &'static str, name: &'static str, default: bool) -> OptionSpec {
    OptionSpec {
        id,
        name,
        kind: Kind::Toggle(default),
    }
}

const fn slider(
    id: &'static str,
    name: &'static str,
    default: f32,
    min: f32,
    max: f32,
    step: f32,
) -> OptionSpec {
    OptionSpec {
        id,
        name,
        kind: Kind::Slider {
            default,
            min,
            max,
            step,
        },
    }
}

const fn choice(
    id: &'static str,
    name: &'static str,
    default: usize,
    names: &'static [&'static str],
) -> OptionSpec {
    OptionSpec {
        id,
        name,
        kind: Kind::Choice { default, names },
    }
}

const fn color(default: usize) -> OptionSpec {
    choice("color", "Color", default, COLOR_NAMES)
}

const fn key(id: &'static str, name: &'static str, default: &'static str) -> OptionSpec {
    OptionSpec {
        id,
        name,
        kind: Kind::Key(default),
    }
}

const fn action(id: &'static str, name: &'static str) -> OptionSpec {
    OptionSpec {
        id,
        name,
        kind: Kind::Action,
    }
}

/// The option every movable widget has; the editor's wheel changes it too.
const SCALE: OptionSpec = slider("scale", "Scale", 1.0, 0.5, 3.0, 0.05);
/// The option every widget with a plate has.
const PLATE: OptionSpec = toggle("plate", "Background", true);

const fn widget(
    id: &'static str,
    name: &'static str,
    description: &'static str,
    enabled: bool,
    (anchor, offset): (Anchor, [f32; 2]),
    options: &'static [OptionSpec],
) -> Module {
    Module {
        id,
        name,
        description,
        category: Category::Hud,
        enabled,
        place: Some(Place { anchor, offset }),
        options,
    }
}

const fn feature(
    category: Category,
    id: &'static str,
    name: &'static str,
    description: &'static str,
    options: &'static [OptionSpec],
) -> Module {
    Module {
        id,
        name,
        description,
        category,
        enabled: false,
        place: None,
        options,
    }
}

/// Moves a widget into another tab.
const fn under(mut module: Module, category: Category) -> Module {
    module.category = category;
    module
}

/// Every module, in menu order.
pub const MODULES: &[Module] = &[
    widget(
        "fps",
        "FPS",
        "Frames drawn each second",
        true,
        ([0, 0], [4.0, 4.0]),
        &[SCALE, PLATE],
    ),
    under(
        widget(
            "cps",
            "CPS",
            "Left and right clicks each second",
            true,
            ([0, 0], [4.0, 20.0]),
            &[
                SCALE,
                PLATE,
                toggle("right", "Right button", true),
                toggle("peak", "Peak", false),
            ],
        ),
        Category::Combat,
    ),
    widget(
        "keystrokes",
        "Keystrokes",
        "Movement keys and mouse buttons as you press them",
        true,
        ([0, 0], [4.0, 74.0]),
        &[
            SCALE,
            toggle("mouse", "Mouse buttons", true),
            toggle("space", "Space bar", true),
            color(0),
        ],
    ),
    under(
        widget(
            "combo",
            "Combo",
            "Hits you land in a row without being hit",
            false,
            ([1, 1], [0.0, 40.0]),
            &[SCALE, PLATE],
        ),
        Category::Combat,
    ),
    under(
        widget(
            "reach",
            "Reach",
            "Distance of your last hit",
            false,
            ([1, 1], [0.0, 58.0]),
            &[
                SCALE,
                PLATE,
                slider("hold", "Seconds shown", 3.0, 1.0, 15.0, 1.0),
            ],
        ),
        Category::Combat,
    ),
    under(
        widget(
            "armor",
            "Armor Status",
            "Armor and held item durability",
            true,
            ([2, 2], [-4.0, -30.0]),
            &[
                SCALE,
                choice("style", "Durability", 0, &["Left", "Percent", "Full"]),
                toggle("held", "Held item", true),
            ],
        ),
        Category::Combat,
    ),
    under(
        widget(
            "potions",
            "Potion Timers",
            "Active effects and the time they have left",
            true,
            ([0, 1], [4.0, 0.0]),
            &[SCALE, toggle("hide", "Hide the game's icons", true)],
        ),
        Category::Combat,
    ),
    widget(
        "coordinates",
        "Coordinates",
        "Position and the direction you face",
        true,
        ([0, 0], [4.0, 36.0]),
        &[
            SCALE,
            PLATE,
            toggle("facing", "Facing", true),
            toggle("biome", "Biome", true),
            toggle("nether", "Nether or Overworld equivalent", false),
            toggle("hide", "Hide the game's line", true),
        ],
    ),
    widget(
        "memory",
        "Memory",
        "Memory the game uses",
        false,
        ([2, 0], [-4.0, 68.0]),
        &[SCALE, PLATE, toggle("percent", "Percent", false)],
    ),
    widget(
        "ping",
        "Ping",
        "Round trip to the server",
        false,
        ([2, 0], [-4.0, 4.0]),
        &[SCALE, PLATE],
    ),
    widget(
        "server",
        "Server",
        "Address of the server you are on",
        false,
        ([2, 0], [-4.0, 20.0]),
        &[SCALE, PLATE],
    ),
    widget(
        "speed",
        "Speedometer",
        "Blocks travelled each second",
        false,
        ([1, 2], [0.0, -70.0]),
        &[SCALE, PLATE, toggle("vertical", "Count falling", false)],
    ),
    widget(
        "clock",
        "Clock",
        "Your local time",
        false,
        ([2, 0], [-4.0, 36.0]),
        &[
            SCALE,
            PLATE,
            toggle("day", "24 hours", true),
            toggle("seconds", "Seconds", false),
        ],
    ),
    widget(
        "session",
        "Session Time",
        "How long you have been playing here",
        false,
        ([2, 0], [-4.0, 52.0]),
        &[SCALE, PLATE],
    ),
    widget(
        "hunger",
        "Saturation",
        "Hunger and hidden saturation",
        false,
        ([1, 2], [0.0, -86.0]),
        &[SCALE, PLATE],
    ),
    widget(
        "scoreboard",
        "Scoreboard",
        "Moves and restyles the sidebar",
        false,
        ([2, 1], [-4.0, 0.0]),
        &[
            SCALE,
            PLATE,
            toggle("scores", "Score numbers", true),
            toggle("hide", "Hide it completely", false),
        ],
    ),
    feature(
        Category::Hud,
        "tab_list",
        "Tab List",
        "How the list of players looks",
        &[
            slider("rows", "Rows in a column", 20.0, 5.0, MOST_ROWS, 1.0),
            slider("height", "Row height", 9.0, 9.0, 18.0, 1.0),
            slider("back", "Background", 0.8, 0.0, 1.0, 0.05),
            slider("row", "Row background", 0.25, 0.0, 1.0, 0.05),
            toggle("heads", "Heads", true),
        ],
    ),
    feature(
        Category::Hud,
        "paperdoll",
        "Paperdoll",
        "Keeps your character in the corner of the screen",
        &[choice("show", "Show", 0, &["Always", "Never"])],
    ),
    under(
        widget(
            "movement",
            "Toggle Sprint/Sneak",
            "Press once to keep sprinting or sneaking",
            false,
            ([0, 2], [4.0, -4.0]),
            &[
                SCALE,
                PLATE,
                toggle("sprint", "Toggle sprint", true),
                toggle("always", "Always sprint", false),
                toggle("sneak", "Toggle sneak", false),
                toggle("status", "Show status", true),
            ],
        ),
        Category::Player,
    ),
    feature(
        Category::Visual,
        "zoom",
        "Zoom",
        "Hold to zoom, scroll to change how far",
        &[
            key("key", "Key", "KeyC"),
            slider("level", "Zoom", 4.0, 1.5, 10.0, 0.5),
            toggle("smooth", "Smooth", true),
            toggle("scroll", "Scroll to adjust", true),
        ],
    ),
    feature(
        Category::Visual,
        "freelook",
        "Freelook",
        "Hold to look around without turning",
        &[key("key", "Key", "AltLeft")],
    ),
    feature(
        Category::Visual,
        "crosshair",
        "Crosshair",
        "Your own crosshair",
        &[
            choice(
                "style",
                "Style",
                0,
                &["Cross", "Cross and dot", "Dot", "Circle"],
            ),
            slider("size", "Length", 4.0, 1.0, 12.0, 1.0),
            slider("gap", "Gap", 2.0, 0.0, 8.0, 1.0),
            slider("width", "Thickness", 1.0, 0.5, 4.0, 0.5),
            color(4),
        ],
    ),
    feature(
        Category::Visual,
        "outline",
        "Block Outline",
        "Outlines the block you look at",
        &[
            color(5),
            slider("width", "Width", 3.0, 1.0, 8.0, 0.5),
            toggle("rainbow", "Rainbow", false),
        ],
    ),
    feature(
        Category::Visual,
        "particles",
        "Particle Multiplier",
        "More or fewer particles from hits and broken blocks",
        &[slider("amount", "Amount", 2.0, 0.0, MOST_PARTICLES, 0.5)],
    ),
    feature(
        Category::Visual,
        "item_physics",
        "Item Physics",
        "Dropped items lie on the ground instead of spinning",
        &[
            toggle("flat", "Lie flat", true),
            toggle("hover", "Hover", false),
            slider("spin", "Spin", 0.0, 0.0, FASTEST_SPIN, 0.25),
        ],
    ),
    feature(
        Category::Visual,
        "motion_blur",
        "Motion Blur",
        "Smears the view as you turn",
        &[slider("strength", "Strength", 0.5, 0.1, 1.0, 0.05)],
    ),
    feature(
        Category::Visual,
        "hit_color",
        "Hit Color",
        "Color of the flash when something is hurt",
        &[
            color(7),
            slider("strength", "Strength", 0.5, 0.1, 1.0, 0.05),
        ],
    ),
    feature(
        Category::Visual,
        "fullbright",
        "Fullbright",
        "See in the dark",
        &[],
    ),
    feature(
        Category::Visual,
        "no_hurt_cam",
        "No Hurt Cam",
        "Keeps the view still when you are hit",
        &[],
    ),
    feature(
        Category::Visual,
        "hand",
        "Hand Motion",
        "How your hand sways and swings",
        &[
            slider("sway", "Sway", 1.0, 0.0, 1.0, 0.05),
            slider("bob", "Bob", 1.0, 0.0, 1.0, 0.05),
            slider("swing", "Swing speed", 1.0, 0.25, 4.0, 0.05),
        ],
    ),
    feature(
        Category::Visual,
        "nametags",
        "Nametags",
        "Size of name tags, and your own",
        &[
            toggle("own", "Show my own", true),
            slider("scale", "Scale", 1.0, 0.5, 3.0, 0.1),
            slider("opacity", "Opacity", 1.0, 0.0, 1.0, 0.05),
        ],
    ),
    feature(
        Category::World,
        "waypoints",
        "Waypoints",
        "Markers for places, and for where you died",
        &[
            action("add", "Add one here"),
            action("remove", "Remove the nearest"),
            action("clear", "Remove all here"),
            key("key", "Add key", "KeyB"),
            toggle("deaths", "Mark deaths", true),
            toggle("beams", "Beams", true),
        ],
    ),
    under(
        widget(
            "map",
            "Minimap",
            "The land around you, and a larger map on a key",
            false,
            ([2, 0], [-4.0, 86.0]),
            &[
                SCALE,
                choice("zoom", "Blocks per cell", 0, ZOOM_NAMES),
                toggle("points", "Show waypoints", true),
                key("key", "Large map key", "KeyM"),
            ],
        ),
        Category::World,
    ),
    feature(
        Category::World,
        "time",
        "Time Changer",
        "Shows another time of day",
        &[slider("hour", "Hour", 12.0, 0.0, 23.75, 0.25)],
    ),
    feature(
        Category::World,
        "weather",
        "Weather Changer",
        "Shows other weather",
        &[choice("kind", "Weather", 0, &["Clear", "Rain", "Thunder"])],
    ),
    feature(
        Category::World,
        "sky",
        "Sky Color",
        "Colors the sky and horizon",
        &[
            color(8),
            slider("strength", "Strength", 0.6, 0.1, 1.0, 0.05),
        ],
    ),
    feature(
        Category::World,
        "fog",
        "No Fog",
        "Removes distance fog",
        &[
            toggle("air", "In air", true),
            toggle("water", "Under water", true),
            toggle("lava", "In lava", false),
        ],
    ),
    feature(
        Category::Player,
        "auto_gg",
        "Auto GG",
        "Sends a message when a game starts or ends",
        &[
            toggle("gg", "When it ends", true),
            choice("gg_text", "Ending message", 0, GG),
            toggle("gl", "When it starts", false),
            choice("gl_text", "Starting message", 0, GL),
            toggle("tip", "Tip everyone afterwards", false),
        ],
    ),
    feature(
        Category::Player,
        "menu",
        "Menu",
        "The key, colors and glass of this menu",
        &[
            key("key", "Open key", "ShiftRight"),
            choice("accent", "Accent", 5, COLOR_NAMES),
            slider("blur", "Background blur", 6.0, 0.0, 24.0, 1.0),
            choice("text", "HUD text", 0, COLOR_NAMES),
        ],
    ),
];

/// The catalogue index of `id`. Panics on an unknown id, which only a typo in this crate causes;
/// a test looks up every id the crate names.
pub const fn index(id: &str) -> usize {
    let mut at = 0;
    while at < MODULES.len() {
        if equal(MODULES[at].id, id) {
            return at;
        }
        at += 1;
    }
    panic!("unknown module")
}

/// The option index of `id` within `module`.
pub const fn option(module: usize, id: &str) -> usize {
    let options = MODULES[module].options;
    let mut at = 0;
    while at < options.len() {
        if equal(options[at].id, id) {
            return at;
        }
        at += 1;
    }
    panic!("unknown module option")
}

/// String equality usable in constants.
const fn equal(left: &str, right: &str) -> bool {
    let (left, right) = (left.as_bytes(), right.as_bytes());
    if left.len() != right.len() {
        return false;
    }
    let mut at = 0;
    while at < left.len() {
        if left[at] != right[at] {
            return false;
        }
        at += 1;
    }
    true
}

/// Names a module, or one of its options, by id and checks it while compiling.
#[macro_export]
macro_rules! module {
    ($id:literal) => {
        const { $crate::modules::index($id) }
    };
    ($id:literal, $option:literal) => {
        (
            const { $crate::modules::index($id) },
            const { $crate::modules::option($crate::modules::index($id), $option) },
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn ids_are_unique_and_defaults_lie_within_their_bounds() {
        let mut ids = BTreeSet::new();
        for module in MODULES {
            assert!(ids.insert(module.id), "{}", module.id);
            let mut options = BTreeSet::new();
            for spec in module.options {
                assert!(options.insert(spec.id), "{}.{}", module.id, spec.id);
                match spec.kind {
                    Kind::Slider {
                        default,
                        min,
                        max,
                        step,
                    } => assert!(min <= default && default <= max && step > 0.0),
                    Kind::Choice { default, names } => assert!(default < names.len()),
                    Kind::Key(name) => assert!(mod_api::control_key_valid(name)),
                    Kind::Toggle(_) | Kind::Action => {}
                }
            }
            assert_eq!(
                module.place.is_some(),
                options.contains("scale") && module.id != "nametags"
            );
        }
    }
}
