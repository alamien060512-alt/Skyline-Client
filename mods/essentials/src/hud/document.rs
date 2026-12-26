//! The HUD's JSON-UI document. Every changing value is a binding [`super::Hud`] sets.

use super::{
    EFFECT_HEIGHT, EFFECTS, GEAR, GEAR_HEIGHT, ICON_ROOM, KEY, KEY_GAP, LARGE_MAP, LINE_HEIGHT,
    MAP, MAP_BORDER, MARKERS, PADDING, ROWS, SPACE_HEIGHT, TEXT_WIDGETS, lines_of,
};
use crate::map::{Colors, SIDE};
use crate::module;
use crate::modules::MODULES;
use crate::table::Table;
use crate::widgets::{Rgba, bind, holding, named, numbered, panel, plate, write};
use serde_json::{Value as Json, json};

const PLATE: Rgba = [0.03, 0.04, 0.07, 0.5];
const FRAME: Rgba = [0.03, 0.04, 0.07, 0.75];

/// Bindings that hide everything.
pub(super) fn hidden() -> Table<Json> {
    MODULES
        .iter()
        .filter(|module| module.place.is_some())
        .map(|module| format!("#{}_on", module.id))
        .chain((0..MARKERS).map(|index| format!("#marker_{index}_on")))
        .chain(
            [
                "#cross_on",
                "#map_large",
                "#guide_x_on",
                "#guide_y_on",
                "#edit",
            ]
            .map(String::from),
        )
        .map(|name| (name, json!(false)))
        .collect()
}

/// The surface as `hud.set-surface` takes it, showing `bindings`.
pub(super) fn surface(bindings: &Table<Json>) -> String {
    let mut controls: Vec<Json> = TEXT_WIDGETS
        .into_iter()
        .map(|module| named(MODULES[module].id, text_widget(module)))
        .collect();
    controls.extend([
        named("keystrokes", keystrokes()),
        named("armor", armor()),
        named("potions", potions()),
        named("scoreboard", scoreboard()),
        named("map", minimap()),
        named("large_map", large_map()),
        named("crosshair", crosshair()),
        named("guide_x", guide("x", json!([0.5, "100%"]))),
        named("guide_y", guide("y", json!(["100%", 0.5]))),
    ]);
    controls.extend((0..MARKERS).map(|index| named(&format!("marker_{index}"), marker(index))));
    let mut document = json!({"namespace":"essentials_hud"});
    document["root"] = holding(json!({"type":"panel","size":["100%","100%"]}), controls);
    document["cells"] = cells();
    write(&json!({"screen":"essentials_hud.root","document":write(&document),"bindings":bindings}))
}

/// What both sizes of the map share.
fn cells() -> Json {
    let colors = Colors::default().palette();
    json!({"type":"custom","renderer":"cinnabar_cells","columns":SIDE,"colors":colors,
        "anchor_from":"top_left","anchor_to":"top_left",
        "bindings":[{"binding_name":"#map","binding_name_override":"#cells"}]})
}

/// The map's cells at `offset`, `side` units wide.
fn image(offset: f32, side: f32) -> Json {
    let image = json!({"size":[side,side],"offset":[offset,offset]});
    panel(
        [0.0; 2],
        [0.0; 2],
        vec![named("image@essentials_hud.cells", image)],
    )
}

fn minimap() -> Json {
    let side = f64::from(MAP + MAP_BORDER * 2.0);
    let frame = plate([0.0, 0.0], [side, side], 3.0, FRAME);
    widget(module!("map"), vec![frame, image(MAP_BORDER, MAP)])
}

/// The same map, larger and in the middle of the screen.
fn large_map() -> Json {
    let side = MAP * LARGE_MAP;
    let outer = f64::from(side + MAP_BORDER * 4.0);
    let frame = plate([0.0, 0.0], [outer, outer], 6.0, FRAME);
    let node = json!({"type":"panel","size":[outer,outer],
        "anchor_from":"center","anchor_to":"center"});
    let map = image(MAP_BORDER * 2.0, side);
    shown(holding(node, numbered(vec![frame, map])), "#map_large")
}

fn shown(node: Json, binding: &str) -> Json {
    bind(node, &[(binding, "#visible")])
}

/// A label in the game's font.
fn label(binding: &str, offset: [f32; 2], color: &str) -> Json {
    json!({"type":"label","text":binding,"localize":false,"shadow":true,
        "anchor_from":"top_left","anchor_to":"top_left","offset":offset,
        "bindings":[{"binding_name":binding},
            {"binding_name":color,"binding_name_override":"#color"}]})
}

/// A placed, scaled and sized widget with the editor's outline.
fn widget(module: usize, mut controls: Vec<Json>) -> Json {
    let spec = &MODULES[module];
    let id = spec.id;
    if spec.options.iter().any(|option| option.id == "plate") {
        let mut background = plate([0.0, 0.0], [0.0, 0.0], 4.0, PLATE);
        background["size"] = json!(["100%", "100%"]);
        controls.insert(0, shown(background, &format!("#{id}_plate")));
    }
    let mut outline = plate([0.0, 0.0], [0.0, 0.0], 3.0, [1.0, 1.0, 1.0, 0.08]);
    outline["size"] = json!(["100%", "100%"]);
    outline["border_width"] = json!(1);
    outline["border_color"] = json!([1.0, 1.0, 1.0, 0.7]);
    controls.push(shown(outline, "#edit"));
    let mut node = panel([0.0, 0.0], [0.0, 0.0], numbered(controls));
    node["cinnabar_transform"] = json!({"scale": 1, "origin": [0, 0]});
    bind(
        node,
        &[
            (&format!("#{id}_on"), "#visible"),
            (&format!("#{id}_at"), "#offset"),
            (&format!("#{id}_scale"), "#cinnabar_scale"),
            (&format!("#{id}_w"), "#size_binding_x_absolute"),
            (&format!("#{id}_h"), "#size_binding_y_absolute"),
        ],
    )
}

fn text_widget(module: usize) -> Json {
    let id = MODULES[module].id;
    let lines = (0..lines_of(module))
        .map(|line| {
            label(
                &format!("#{id}_{line}"),
                [PADDING, PADDING - 1.0 + LINE_HEIGHT * line as f32],
                "#text",
            )
        })
        .collect();
    widget(module, lines)
}

/// One key cap filling `size`.
fn key(index: usize, offset: [f32; 2], size: [f32; 2]) -> Json {
    let binding = format!("#key_{index}");
    let caption = json!({"type":"label","text":format!("{binding}_name"),"localize":false,
        "bindings":[{"binding_name":format!("{binding}_name")},
            {"binding_name":format!("{binding}_text"),"binding_name_override":"#color"}]});
    let (offset, size) = (offset.map(f64::from), size.map(f64::from));
    panel(
        offset,
        size,
        numbered(vec![
            bind(plate([0.0, 0.0], size, 3.0, PLATE), &[(&binding, "#color")]),
            caption,
        ]),
    )
}

fn keystrokes() -> Json {
    let step = KEY + KEY_GAP;
    let width = KEY * 3.0 + KEY_GAP * 2.0;
    let half = (width - KEY_GAP) / 2.0;
    let row = |controls: Vec<Json>, name: &str| {
        bind(
            panel(
                [0.0, 0.0],
                [f64::from(width), f64::from(KEY)],
                numbered(controls),
            ),
            &[
                (&format!("#keys_{name}"), "#visible"),
                (&format!("#keys_{name}_at"), "#offset"),
            ],
        )
    };
    widget(
        module!("keystrokes"),
        vec![
            key(0, [step, 0.0], [KEY, KEY]),
            key(1, [0.0, step], [KEY, KEY]),
            key(2, [step, step], [KEY, KEY]),
            key(3, [step * 2.0, step], [KEY, KEY]),
            row(
                vec![
                    key(4, [0.0, 0.0], [half, KEY]),
                    key(5, [half + KEY_GAP, 0.0], [half, KEY]),
                ],
                "mouse",
            ),
            row(vec![key(6, [0.0, 0.0], [width, SPACE_HEIGHT])], "space"),
        ],
    )
}

fn armor() -> Json {
    let rows = (0..GEAR)
        .map(|row| {
            let icon = json!({"type":"custom","renderer":"inventory_item_renderer","size":[16,16],
                "anchor_from":"top_left","anchor_to":"top_left",
                "bindings":[{"binding_name":format!("#gear_{row}"),
                    "binding_name_override":"#item_renderer_data"}]});
            shown(
                panel(
                    [0.0, f64::from(GEAR_HEIGHT) * row as f64],
                    [0.0, 0.0],
                    numbered(vec![
                        icon,
                        label(
                            &format!("#gear_{row}_text"),
                            [ICON_ROOM - 1.0, 4.0],
                            &format!("#gear_{row}_color"),
                        ),
                    ]),
                ),
                &format!("#gear_{row}_on"),
            )
        })
        .collect();
    widget(module!("armor"), rows)
}

fn potions() -> Json {
    let rows = (0..EFFECTS)
        .map(|row| {
            let icon = json!({"type":"image","texture":"textures/ui/White","size":[18,18],
                "anchor_from":"top_left","anchor_to":"top_left",
                "bindings":[
                    {"binding_name":format!("#effect_{row}_icon"),"binding_name_override":"#texture"},
                    {"binding_name":format!("#effect_{row}_icon_on"),"binding_name_override":"#visible"}]});
            shown(
                panel(
                    [0.0, f64::from(EFFECT_HEIGHT) * row as f64],
                    [0.0, 0.0],
                    numbered(vec![
                        icon,
                        label(&format!("#effect_{row}_name"), [ICON_ROOM + 2.0, 0.0], "#text"),
                        label(&format!("#effect_{row}_time"), [ICON_ROOM + 2.0, 9.0], "#text"),
                    ]),
                ),
                &format!("#effect_{row}_on"),
            )
        })
        .collect();
    widget(module!("potions"), rows)
}

fn scoreboard() -> Json {
    let mut title = label("#sidebar_title", [0.0, PADDING], "#text");
    title["anchor_from"] = json!("top_middle");
    title["anchor_to"] = json!("top_middle");
    let mut controls = vec![title];
    for row in 0..ROWS {
        let y = PADDING + LINE_HEIGHT * (row + 1) as f32;
        controls.push(label(&format!("#sidebar_{row}"), [PADDING, y], "#text"));
        let mut score = label(&format!("#sidebar_{row}_score"), [-PADDING, y], "#text");
        score["anchor_from"] = json!("top_right");
        score["anchor_to"] = json!("top_right");
        controls.push(score);
    }
    widget(module!("scoreboard"), controls)
}

fn crosshair() -> Json {
    let bar = |offset: &str, size: [&str; 2]| {
        json!({"type":"custom","renderer":"cinnabar_rounded_rectangle","size":[1,1],"radius":0,
            "color":[1,1,1,1],"bindings":[
                {"binding_name":offset,"binding_name_override":"#offset"},
                {"binding_name":"#cross_color","binding_name_override":"#color"},
                {"binding_name":size[0],"binding_name_override":"#size_binding_x_absolute"},
                {"binding_name":size[1],"binding_name_override":"#size_binding_y_absolute"}]})
    };
    let (across, along) = (
        ["#cross_length", "#cross_width"],
        ["#cross_width", "#cross_length"],
    );
    let lines = json!({"type":"panel","size":[0,0],"controls":numbered(vec![
        bar("#cross_up", along), bar("#cross_down", along),
        bar("#cross_left", across), bar("#cross_right", across)])});
    let dot = json!({"type":"custom","renderer":"cinnabar_rounded_rectangle","size":[2,2],
        "radius":1,"color":[1,1,1,1],"bindings":[
            {"binding_name":"#cross_color","binding_name_override":"#color"},
            {"binding_name":"#cross_dot_size","binding_name_override":"#size_binding_x_absolute"},
            {"binding_name":"#cross_dot_size","binding_name_override":"#size_binding_y_absolute"}]});
    let ring = json!({"type":"custom","renderer":"cinnabar_rounded_rectangle","size":[12,12],
        "radius":64,"color":[0,0,0,0],"border_width":1.2,"border_color":[1,1,1,1],"bindings":[
            {"binding_name":"#cross_color","binding_name_override":"#border_color"},
            {"binding_name":"#cross_ring_size","binding_name_override":"#size_binding_x_absolute"},
            {"binding_name":"#cross_ring_size","binding_name_override":"#size_binding_y_absolute"}]});
    shown(
        json!({"type":"panel","size":[0,0],"controls":numbered(vec![
            shown(lines, "#cross_lines"),
            shown(dot, "#cross_dot"),
            shown(ring, "#cross_ring"),
        ])}),
        "#cross_on",
    )
}

/// A line across the screen that a dragged widget is snapped to.
fn guide(axis: &str, size: Json) -> Json {
    let mut line = plate([0.0, 0.0], [0.0, 0.0], 0.0, [0.4, 0.8, 1.0, 0.9]);
    line["size"] = size;
    bind(
        line,
        &[
            (&format!("#guide_{axis}_on"), "#visible"),
            (&format!("#guide_{axis}"), "#offset"),
        ],
    )
}

/// A waypoint's dot and label, projected from the world.
fn marker(index: usize) -> Json {
    let name = format!("#marker_{index}");
    let mut text = label(
        &format!("{name}_text"),
        [0.0, -10.0],
        &format!("{name}_color"),
    );
    let mut dot = plate([-2.0, -2.0], [4.0, 4.0], 2.0, [1.0; 4]);
    for (node, offset) in [(&mut text, [0, -10]), (&mut dot, [0, 0])] {
        node["anchor_from"] = json!("center");
        node["anchor_to"] = json!("center");
        node["offset"] = json!(offset);
    }
    let projected = bind(
        panel(
            [0.0, 0.0],
            [0.0, 0.0],
            numbered(vec![
                bind(dot, &[(&format!("{name}_color"), "#color")]),
                text,
            ]),
        ),
        &[(&name, "#offset"), (&format!("{name}_visible"), "#visible")],
    );
    shown(
        panel([0.0, 0.0], [0.0, 0.0], vec![named("point", projected)]),
        &format!("{name}_on"),
    )
}
