//! The menu's panel document: a dark rounded window holding a grid of module cards.

use super::{Category, Menu, PROFILES, TABS, Target};
use crate::config::Store;
use crate::modules::{Kind, MODULES};
use crate::widgets::{
    CARD, MUTED, Rgba, TEXT, TRACK, bind, button, centered, compact, holding, named, numbered,
    panel as group, plate, star, text, write,
};
use serde_json::{Value as Json, json};

/// The window's navy glass, the raised cards and rows on it, and their hairline edges.
const BODY: Rgba = [0.043, 0.063, 0.086, 0.96];
const PANEL: Rgba = [0.098, 0.129, 0.165, 1.0];
const EDGE: Rgba = [0.62, 0.9, 1.0, 0.16];
/// Corner radii of the window, its cards, and its smaller buttons and rows.
const WINDOW_RADIUS: f64 = 12.0;
const CARD_RADIUS: f64 = 8.0;
const RADIUS: f64 = 6.0;
const HEADER_HEIGHT: f64 = 32.0;
const WINDOW: [f64; 2] = [500.0, 300.0];
/// The window with its margin, which small screens shrink to fit.
const REFERENCE: [f64; 2] = [520.0, 316.0];
/// Where the content right of the tabs starts, and its size.
const CONTENT: [f64; 2] = [112.0, 40.0];
const CONTENT_SIZE: [f64; 2] = [380.0, 252.0];
const TILE: [f64; 2] = [124.0, 63.0];
const COLUMNS: usize = 3;
const OPTION_HEIGHT: f64 = 24.0;
/// A module card's state bar.
const ENABLED: Rgba = [0.13, 0.62, 0.36, 1.0];
const DISABLED: Rgba = [0.66, 0.13, 0.26, 1.0];
const HOVER: Rgba = [1.0, 1.0, 1.0, 0.09];
/// The knob of a switch that is off.
const REST: Rgba = [1.0, 1.0, 1.0, 0.75];
const SWITCH: [f64; 2] = [24.0, 12.0];
/// The button of a choice, key or action option.
const CAPTION: [f64; 2] = [110.0, 18.0];

/// Shows `node` while the bool binding is true.
fn shown(node: Json, binding: &str) -> Json {
    bind(node, &[(binding, "#visible")])
}

/// A plate drawn in the accent color.
fn accent(offset: [f64; 2], size: [f64; 2], radius: f64, binding: &str) -> Json {
    bind(
        plate(offset, size, radius, [1.0; 4]),
        &[(binding, "#color")],
    )
}

/// A plate that lights up under the pointer of control `index`.
fn hover(index: usize, size: [f64; 2], radius: f64) -> Json {
    bind(
        plate([0.0, 0.0], size, radius, HOVER),
        &[(&format!("#row_{index}_hover"), "#alpha")],
    )
}

fn press(index: usize) -> String {
    format!("mod.control:{index}")
}

/// A captioned button for control `index`.
fn caption(index: usize, offset: [f64; 2], size: [f64; 2], label: &str) -> Json {
    button(
        &press(index),
        offset,
        size,
        numbered(vec![
            plate([0.0, 0.0], size, RADIUS, CARD),
            hover(index, size, RADIUS),
            centered(label, [0.0, 0.0], size, 0.75, TEXT),
        ]),
    )
}

/// A switch following two bool bindings.
fn switch(offset: [f64; 2], on: &str, off: &str) -> Json {
    group(
        offset,
        SWITCH,
        numbered(vec![
            shown(plate([0.0, 0.0], SWITCH, 6.0, TRACK), off),
            shown(
                group(
                    [0.0, 0.0],
                    SWITCH,
                    numbered(vec![
                        accent([0.0, 0.0], SWITCH, 6.0, "#accent"),
                        plate([13.5, 1.5], [9.0, 9.0], 4.5, [1.0; 4]),
                    ]),
                ),
                on,
            ),
            shown(plate([1.5, 1.5], [9.0, 9.0], 4.5, REST), off),
        ]),
    )
}

pub(super) fn panel(menu: &Menu, store: &Store) -> Json {
    let mut document = json!({"namespace":"essentials"});
    document["screen"] = holding(
        json!({"type":"screen","size":["100%","100%"]}),
        vec![
            named("window", shown(window(menu), "#menu_on")),
            named("editor", shown(editor(menu), "#editor_on")),
        ],
    );
    let controls: Vec<Json> = menu
        .targets
        .iter()
        .enumerate()
        .map(|(index, target)| menu.control(index, target, store))
        .collect();
    let mut panel = json!({
        "reference_size": REFERENCE,
        "motion": true,
        "capture_key": menu.capturing(),
        "show_gameplay_hud": menu.editing,
        "surface": {
            "screen": "essentials.screen",
            "document": write(&compact(document, "essentials", &repeated())),
            "transitions": {"#world_blur": {"duration": 0.12, "from": 0, "exit": 0}},
            "collections": {"modules": {
                "definition": {
                    "columns": COLUMNS,
                    "viewport": CONTENT_SIZE,
                    "template": {
                        "screen": "essentials_tile.root",
                        "document": write(&tile()),
                    },
                },
                "order": menu.shown.order,
            }},
        },
    });
    // Moved in, because `json!` would copy every node of them.
    panel["controls"] = Json::Array(controls);
    let surface = &mut panel["surface"];
    surface["bindings"] = Json::Object(super::bindings(&menu.shown, None));
    surface["collections"]["modules"]["definition"]["items"] = Json::Array(items(menu));
    panel
}

/// The plates every option row draws.
fn repeated() -> Vec<(&'static str, Json)> {
    vec![
        ("row", row_plate(0.0)),
        ("off", plate([0.0, 0.0], SWITCH, 6.0, TRACK)),
        ("on", plate([0.0, 0.0], SWITCH, 6.0, [1.0; 4])),
        ("knob", plate([13.5, 1.5], [9.0, 9.0], 4.5, [1.0; 4])),
        ("rest", plate([1.5, 1.5], [9.0, 9.0], 4.5, REST)),
        ("cap", plate([0.0, 0.0], CAPTION, RADIUS, CARD)),
        ("over", plate([0.0, 0.0], CAPTION, RADIUS, HOVER)),
        ("track", plate([0.0, 7.0], [150.0, 4.0], 0.0, TRACK)),
        ("fill", plate([0.0, 7.0], [150.0, 4.0], 0.0, [1.0; 4])),
        ("number", plate([0.0, 0.0], [34.0, 18.0], RADIUS, HOVER)),
    ]
    .into_iter()
    .map(|(name, mut plate)| {
        if name == "row"
            && let Some(plate) = plate.as_object_mut()
        {
            plate.remove("offset");
        }
        (name, plate)
    })
    .collect()
}

/// The background of an option row at `y`.
fn row_plate(y: f64) -> Json {
    plate(
        [0.0, y],
        [CONTENT_SIZE[0] - 6.0, OPTION_HEIGHT - 3.0],
        RADIUS,
        PANEL,
    )
}

/// The window: a light header over tabs and one of the module list, an option page or the share
/// page.
fn window(menu: &Menu) -> Json {
    let mut controls = vec![
        plate([0.0, 0.0], WINDOW, WINDOW_RADIUS, EDGE),
        plate(
            [1.0, 1.0],
            [WINDOW[0] - 2.0, WINDOW[1] - 2.0],
            WINDOW_RADIUS - 1.0,
            BODY,
        ),
        plate([1.0, HEADER_HEIGHT], [WINDOW[0] - 2.0, 1.0], 0.0, EDGE),
        plate(
            [104.0, HEADER_HEIGHT + 1.0],
            [1.0, WINDOW[1] - HEADER_HEIGHT - 2.0],
            0.0,
            EDGE,
        ),
        text("HUD Modules", [12.0, 12.0], 0.95, TEXT),
    ];
    controls.extend(tabs(menu));
    controls.extend(header(menu));
    controls.push(shown(
        group(
            CONTENT,
            CONTENT_SIZE,
            vec![named(
                "modules",
                json!({"type":"panel","cinnabar_collection":"modules","size":CONTENT_SIZE,
                    "anchor_from":"top_left","anchor_to":"top_left"}),
            )],
        ),
        "#grid_on",
    ));
    controls.push(shown(
        centered("Nothing here yet", CONTENT, CONTENT_SIZE, 0.9, MUTED),
        "#none_found",
    ));
    controls.push(shown(share(menu), "#share_on"));
    for (index, module) in MODULES.iter().enumerate() {
        controls.push(shown(page(menu, index), &format!("#page_{}", module.id)));
    }
    holding(json!({"type":"panel","size":WINDOW}), numbered(controls))
}

fn tabs(menu: &Menu) -> Vec<Json> {
    let names = ["Favorites", "All"]
        .into_iter()
        .chain(Category::ALL.map(Category::name));
    let mut controls: Vec<Json> = names
        .enumerate()
        .map(|(tab, name)| {
            let index = menu.at(&Target::Tab(tab));
            let size = [88.0, 20.0];
            button(
                &press(index),
                [8.0, 40.0 + 22.0 * tab as f64],
                size,
                numbered(vec![
                    shown(
                        accent([0.0, 0.0], size, RADIUS, "#accent_soft"),
                        &format!("#tab_{tab}"),
                    ),
                    hover(index, size, RADIUS),
                    text(name, [9.0, 6.0], 0.8, TEXT),
                ]),
            )
        })
        .collect();
    let below = 44.0 + 22.0 * TABS as f64;
    controls.push(caption(
        menu.at(&Target::Edit),
        [8.0, below],
        [88.0, 20.0],
        "Edit HUD",
    ));
    controls.push(text("Profile", [10.0, below + 30.0], 0.65, MUTED));
    for profile in 0..PROFILES {
        let index = menu.at(&Target::Profile(profile));
        let (offset, size) = ([8.0 + 30.0 * profile as f64, below + 41.0], [28.0, 18.0]);
        controls.push(button(
            &press(index),
            offset,
            size,
            numbered(vec![
                plate([0.0, 0.0], size, RADIUS, CARD),
                shown(
                    accent([0.0, 0.0], size, RADIUS, "#accent_soft"),
                    &format!("#profile_{profile}"),
                ),
                hover(index, size, RADIUS),
                centered(&(profile + 1).to_string(), [0.0, 0.0], size, 0.75, TEXT),
            ]),
        ));
    }
    controls.push(caption(
        menu.at(&Target::Share),
        [8.0, below + 62.0],
        [88.0, 18.0],
        "Share or reset",
    ));
    controls
}

/// The search box and the close button.
fn header(menu: &Menu) -> Vec<Json> {
    let search = menu.at(&Target::Search);
    let size = [330.0, 20.0];
    vec![
        button(
            &format!("mod.edit:{search}"),
            [CONTENT[0], 12.0],
            size,
            numbered(vec![
                plate([0.0, 0.0], size, RADIUS, PANEL),
                hover(search, size, RADIUS),
                shown(
                    text("Search modules", [9.0, 6.0], 0.8, MUTED),
                    "#search_empty",
                ),
                text(&format!("#row_{search}_value"), [9.0, 6.0], 0.8, TEXT),
            ]),
        ),
        button(
            "mod.close",
            [WINDOW[0] - 32.0, 12.0],
            [20.0, 20.0],
            numbered(vec![
                plate([0.0, 0.0], [20.0, 20.0], RADIUS, CARD),
                json!({"type":"custom","renderer":"cinnabar_vector_path","size":[8,8],
                    "view_box":[0,0,8,8],"paths":[[[0.5,0.5],[7.5,7.5]],[[7.5,0.5],[0.5,7.5]]],
                    "stroke_width":1.3,"closed":false,"color":TEXT}),
            ]),
        ),
    ]
}

/// The template of one module card: its name, its switch and a favorite star, outlined in the
/// accent color while the module is on. The rest of the card opens the module's page.
/// A state bar's word, centred on it.
fn centered_label(label: &str, bar: [f64; 2]) -> Json {
    centered(label, [0.0, 4.5], [bar[0], 8.0], 0.68, TEXT)
}

fn tile() -> Json {
    let size = [TILE[0] - 5.0, TILE[1] - 5.0];
    let inner = [size[0] - 2.0, size[1] - 2.0];
    let field = |name: &str| format!("#item_{name}");
    let on = field("toggle_toggle_enabled");
    let off = field("toggle_toggle_disabled");
    let bar = [size[0] - 8.0, 17.0];
    json!({"namespace":"essentials_tile","root":{"type":"panel","size":TILE,"controls":numbered(vec![
        button("mod.item:open", [0.0, 0.0], size, numbered(vec![
            plate([0.0, 0.0], size, CARD_RADIUS, EDGE),
            shown(accent([0.0, 0.0], size, CARD_RADIUS, "#accent"), &on),
            plate([1.0, 1.0], inner, CARD_RADIUS - 1.0, PANEL),
            shown(accent([1.0, 1.0], inner, CARD_RADIUS - 1.0, "#accent_soft"), &on),
            bind(plate([0.0, 0.0], size, CARD_RADIUS, HOVER), &[(&field("open_hover"), "#alpha")]),
            centered("#item_name", [4.0, 14.0], [size[0] - 8.0, 14.0], 0.8, TEXT),
        ])),
        button("mod.item:toggle", [4.0, size[1] - 21.0], bar, numbered(vec![
            shown(plate([0.0, 0.0], bar, CARD_RADIUS - 2.0, ENABLED), &on),
            shown(centered_label("ENABLED", bar), &on),
            shown(plate([0.0, 0.0], bar, CARD_RADIUS - 2.0, DISABLED), &off),
            shown(centered_label("DISABLED", bar), &off),
        ])),
        button("mod.item:pin", [size[0] - 17.0, 3.0], [14.0, 14.0], numbered(vec![
            shown(star([3.0, 3.0], 8.0, false, MUTED), &field("pin_toggle_disabled")),
            shown(star([3.0, 3.0], 8.0, true, [1.0, 0.82, 0.3, 1.0]), &field("pin_toggle_enabled")),
        ])),
    ])}})
}

fn items(menu: &Menu) -> Vec<Json> {
    MODULES
        .iter()
        .enumerate()
        .map(|(index, module)| {
            json!({
                "values": {"#item_name": module.name},
                "controls": {
                    "open": menu.at(&Target::Open(index)),
                    "toggle": menu.at(&Target::Toggle(index)),
                    "pin": menu.at(&Target::Pin(index)),
                },
            })
        })
        .collect()
}

/// A page's back button, name and explanation.
fn heading(menu: &Menu, name: &str, description: &str) -> Vec<Json> {
    vec![
        caption(menu.at(&Target::Back), [0.0, 4.0], [44.0, 18.0], "Back"),
        text(name, [54.0, 1.0], 1.05, TEXT),
        text(description, [54.0, 15.0], 0.62, MUTED),
    ]
}

/// One module's options.
fn page(menu: &Menu, module: usize) -> Json {
    let spec = &MODULES[module];
    let mut controls = heading(menu, spec.name, spec.description);
    let toggle = menu.at(&Target::Toggle(module));
    controls.push(button(
        &press(toggle),
        [CONTENT_SIZE[0] - 42.0, 4.0],
        [36.0, 18.0],
        numbered(vec![switch(
            [6.0, 3.0],
            &format!("#row_{toggle}_toggle_enabled"),
            &format!("#row_{toggle}_toggle_disabled"),
        )]),
    ));
    if spec.options.is_empty() {
        controls.push(text("Nothing to adjust.", [2.0, 40.0], 0.8, MUTED));
    }
    for (option, spec) in spec.options.iter().enumerate() {
        let index = menu.at(&Target::Option(module, option));
        let y = 34.0 + OPTION_HEIGHT * option as f64;
        controls.push(row_plate(y));
        controls.push(text(spec.name, [10.0, y + 6.0], 0.78, TEXT));
        controls.push(option_control(index, spec.kind, y + 1.5));
    }
    group(CONTENT, CONTENT_SIZE, numbered(controls))
}

/// The right-hand side of an option row.
fn option_control(index: usize, kind: Kind, y: f64) -> Json {
    let right = CONTENT_SIZE[0] - 12.0;
    let size = CAPTION;
    match kind {
        Kind::Toggle(_) => button(
            &press(index),
            [right - 34.0, y],
            [34.0, 18.0],
            numbered(vec![
                hover(index, [34.0, 18.0], RADIUS),
                switch(
                    [5.0, 3.0],
                    &format!("#row_{index}_toggle_enabled"),
                    &format!("#row_{index}_toggle_disabled"),
                ),
            ]),
        ),
        Kind::Slider { .. } => {
            let track = [150.0, 18.0];
            group(
                [right - 190.0, y],
                [190.0, 18.0],
                numbered(vec![
                    button(
                        &press(index),
                        [0.0, 0.0],
                        track,
                        numbered(vec![
                            plate([0.0, 7.0], [track[0], 4.0], 0.0, TRACK),
                            bind(
                                accent([0.0, 7.0], [track[0], 4.0], 2.0, "#accent"),
                                &[(&format!("#row_{index}_fill"), "#size_binding_x")],
                            ),
                        ]),
                    ),
                    button(
                        &format!("mod.edit:{index}"),
                        [156.0, 0.0],
                        [34.0, 18.0],
                        numbered(vec![
                            hover(index, [34.0, 18.0], RADIUS),
                            centered(
                                &format!("#row_{index}_value"),
                                [0.0, 0.0],
                                [34.0, 18.0],
                                0.72,
                                TEXT,
                            ),
                        ]),
                    ),
                ]),
            )
        }
        Kind::Choice { .. } | Kind::Action => caption(
            index,
            [right - size[0], y],
            size,
            &format!("#row_{index}_label"),
        ),
        Kind::Key(_) => caption(
            index,
            [right - size[0], y],
            size,
            &format!("#row_{index}_value"),
        ),
    }
}

/// The profile code field and the reset button.
fn share(menu: &Menu) -> Json {
    let code = menu.at(&Target::Code);
    let reset = menu.at(&Target::ResetProfile);
    let width = CONTENT_SIZE[0] - 6.0;
    let mut value = text(&format!("#row_{code}_value"), [9.0, 8.0], 0.7, TEXT);
    value["size"] = json!([width - 18.0, 10.0]);
    let mut controls = heading(
        menu,
        "Share this profile",
        "Copy the code to send it. Paste one and press Enter to use it. Keys stay yours.",
    );
    controls.extend([
        button(
            &format!("mod.edit:{code}"),
            [0.0, 40.0],
            [width, 26.0],
            numbered(vec![
                plate([0.0, 0.0], [width, 26.0], RADIUS, CARD),
                hover(code, [width, 26.0], RADIUS),
                group([0.0, 0.0], [width, 26.0], vec![named("value", value)]),
            ]),
        ),
        text("#notice", [2.0, 74.0], 0.72, MUTED),
        caption(
            reset,
            [0.0, 96.0],
            [130.0, 20.0],
            &format!("#row_{reset}_label"),
        ),
    ]);
    group(CONTENT, CONTENT_SIZE, numbered(controls))
}

/// The bar shown while widgets are being moved.
fn editor(menu: &Menu) -> Json {
    let size = [330.0, 28.0];
    json!({"type":"panel","size":size,"anchor_from":"top_middle","anchor_to":"top_middle",
    "offset":[0, 24],"controls":numbered(vec![
        plate([0.0, 0.0], size, CARD_RADIUS, BODY),
        text("Drag to move, scroll to resize", [12.0, 10.0], 0.78, TEXT),
        caption(menu.at(&Target::ResetPlaces), [size[0] - 134.0, 5.0], [72.0, 18.0], "Reset places"),
        caption(menu.at(&Target::Done), [size[0] - 56.0, 5.0], [50.0, 18.0], "Done"),
    ])})
}
