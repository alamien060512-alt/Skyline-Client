//! JSON-UI building blocks shared by the menu and the HUD, and the mod's own look.

use serde_json::{Value as Json, json};

/// The host's smooth face, named as `font_type` names it.
pub const SANS: &str = "mod_panel_sans";

/// Straight RGBA.
pub type Rgba = [f64; 4];

pub const TEXT: Rgba = [0.93, 0.95, 1.0, 1.0];
pub const MUTED: Rgba = [0.66, 0.7, 0.8, 1.0];
pub const CARD: Rgba = [1.0, 1.0, 1.0, 0.07];
pub const TRACK: Rgba = [1.0, 1.0, 1.0, 0.16];

/// Pins a control's top left to its parent's.
fn pinned(mut node: Json, offset: [f64; 2]) -> Json {
    node["anchor_from"] = json!("top_left");
    node["anchor_to"] = json!("top_left");
    if offset != [0.0, 0.0] {
        node["offset"] = json!(offset);
    }
    node
}

/// Writes whole numbers without a fraction, which every document has hundreds of.
fn shorten(node: &mut Json) {
    match node {
        Json::Number(number) => {
            if let Some(value) = number.as_f64().filter(|_| number.is_f64())
                && value.fract() == 0.0
                && value.abs() < f64::from(i32::MAX)
            {
                *node = json!(value as i32);
            }
        }
        Json::Array(items) => items.iter_mut().for_each(shorten),
        Json::Object(fields) => fields.values_mut().for_each(shorten),
        _ => {}
    }
}

/// Adds bindings of a surface value to a node's property.
pub fn bind(mut node: Json, bindings: &[(&str, &str)]) -> Json {
    let list = bindings
        .iter()
        .map(|(name, target)| json!({"binding_name":name,"binding_name_override":target}));
    match node["bindings"].as_array_mut() {
        Some(existing) => existing.extend(list),
        None => node["bindings"] = list.collect(),
    }
    node
}

/// Gives a node its children by moving them; `json!` would copy every level again.
pub fn holding(mut node: Json, controls: Vec<Json>) -> Json {
    node["controls"] = Json::Array(controls);
    node
}

/// A plain container.
pub fn panel(offset: [f64; 2], size: [f64; 2], controls: Vec<Json>) -> Json {
    holding(
        pinned(json!({"type":"panel","size":size}), offset),
        controls,
    )
}

/// Names one child.
pub fn named(name: &str, node: Json) -> Json {
    Json::Object([(name.to_owned(), node)].into_iter().collect())
}

/// Names children by their position.
pub fn numbered(nodes: Vec<Json>) -> Vec<Json> {
    nodes
        .into_iter()
        .enumerate()
        .map(|(index, node)| named(&format!("c{index}"), node))
        .collect()
}

/// A rounded rectangle.
pub fn plate(offset: [f64; 2], size: [f64; 2], radius: f64, color: Rgba) -> Json {
    pinned(
        json!({"type":"custom","renderer":"cinnabar_rounded_rectangle","size":size,
            "radius":radius,"color":color}),
        offset,
    )
}

/// A smooth menu label, bound when `text` starts with `#`.
pub fn text(content: &str, offset: [f64; 2], scale: f64, color: Rgba) -> Json {
    let mut node = pinned(
        json!({"type":"label","text":content,"localize":false,"font_type":SANS,
            "font_scale_factor":scale,"color":color}),
        offset,
    );
    if content.starts_with('#') {
        node["bindings"] = json!([{ "binding_name": content }]);
    }
    node
}

/// A label centred in a box of `size` at `offset`.
pub fn centered(content: &str, offset: [f64; 2], size: [f64; 2], scale: f64, color: Rgba) -> Json {
    let mut label = text(content, [0.0, 0.0], scale, color);
    label["anchor_from"] = json!("center");
    label["anchor_to"] = json!("center");
    panel(offset, size, vec![named("text", label)])
}

/// An invisible hit area routed to `action`, drawing `controls`.
pub fn button(action: &str, offset: [f64; 2], size: [f64; 2], controls: Vec<Json>) -> Json {
    let node = json!({"type":"button","size":size,
        "button_mappings":[{"from_button_id":"button.menu_select",
            "to_button_id":action,"mapping_type":"pressed"}]});
    holding(pinned(node, offset), controls)
}

/// A five-pointed star, filled or outlined, in a 16 by 16 box.
pub fn star(offset: [f64; 2], size: f64, filled: bool, color: Rgba) -> Json {
    let points: Vec<[f64; 2]> = (0..10)
        .map(|corner| {
            let radius = if corner % 2 == 0 { 7.5 } else { 3.2 };
            let angle = std::f64::consts::PI * f64::from(corner) / 5.0;
            let round = |value: f64| (value * 100.0).round() / 100.0;
            [
                round(8.0 + radius * angle.sin()),
                round(8.4 - radius * angle.cos()),
            ]
        })
        .collect();
    let mut node = json!({"type":"custom","renderer":"cinnabar_vector_path","size":[size,size],
        "view_box":[0,0,16,16],"paths":[points],"closed":true,"color":color});
    if !filled {
        node["stroke_width"] = json!(1.2);
    }
    pinned(node, offset)
}

/// Writes a value as text; its `Display` costs far more fuel.
pub fn write(value: &Json) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// Moves properties most controls repeat into base definitions of `namespace`, so a large
/// document stays within the host's size limit. The document draws the same. `repeated` lists
/// more bases to try before the plain ones.
pub fn compact(mut document: Json, namespace: &str, repeated: &[(&'static str, Json)]) -> Json {
    let pinned = |mut base: Json| {
        base["anchor_from"] = json!("top_left");
        base["anchor_to"] = json!("top_left");
        base
    };
    let mut bases = repeated.to_vec();
    bases.extend([
        (
            "t",
            pinned(json!({"type":"label","localize":false,"font_type":SANS})),
        ),
        (
            "r",
            pinned(json!({"type":"custom","renderer":"cinnabar_rounded_rectangle"})),
        ),
        (
            "c",
            json!({"type":"label","localize":false,"font_type":SANS,
                "anchor_from":"center","anchor_to":"center"}),
        ),
        ("p", pinned(json!({"type":"panel"}))),
        ("b", pinned(json!({"type":"button"}))),
    ]);
    for (name, control) in document.as_object_mut().into_iter().flatten() {
        if name != "namespace" {
            inherit(control, namespace, &bases);
        }
    }
    for (name, base) in bases {
        document[name] = base;
    }
    shorten(&mut document);
    document
}

/// Rewrites every named child that repeats a whole base to inherit it instead.
fn inherit(control: &mut Json, namespace: &str, bases: &[(&str, Json)]) {
    let children = control.get_mut("controls").and_then(Json::as_array_mut);
    for child in children
        .into_iter()
        .flatten()
        .filter_map(Json::as_object_mut)
    {
        for (name, mut node) in std::mem::take(child) {
            inherit(&mut node, namespace, bases);
            let base = bases.iter().find_map(|(base, repeated)| {
                let (node, repeated) = (node.as_object()?, repeated.as_object()?);
                repeated
                    .iter()
                    .all(|(key, value)| node.get(key) == Some(value))
                    .then_some((base, repeated))
            });
            let name = if let (Some((base, repeated)), Some(node)) = (base, node.as_object_mut()) {
                node.retain(|key, _| !repeated.contains_key(key));
                format!("{name}@{namespace}.{base}")
            } else {
                name
            };
            child.insert(name, node);
        }
    }
}
