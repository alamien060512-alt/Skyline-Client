use super::*;
use crate::config::Value;
use ui::mod_panel::{Surface, SurfacePatch, SurfaceRole, SurfaceValue};

const SCREEN: [f32; 2] = [640.0, 360.0];

fn measure(text: &str) -> f32 {
    text.chars().count() as f32 * 6.0
}

fn scene(profile: &Profile, editing: bool) -> Scene<'_> {
    Scene {
        profile,
        screen: SCREEN,
        editing: editing.then_some(Editing {
            guides: [Some(320.0), None],
        }),
        refused: &[],
    }
}

fn everything() -> Profile {
    let mut profile = Profile::default();
    for index in 0..MODULES.len() {
        profile.state_mut(index).enabled = true;
    }
    profile
}

/// Applies a patch as the host would.
fn apply(surface: &Surface, patch: &str) -> Surface {
    assert!(
        patch.len() <= ui::mod_panel::MAX_SURFACE_PATCH_BYTES,
        "{}",
        patch.len()
    );
    let surface = SurfacePatch::parse(patch)
        .unwrap()
        .apply(surface, SurfaceRole::Hud)
        .unwrap();
    surface.validate_hud().unwrap();
    surface
}

fn first() -> Surface {
    let surface = document::surface(&document::hidden());
    let surface: Surface = serde_json::from_str(&surface).unwrap();
    surface.validate_hud().unwrap();
    surface
}

#[test]
fn the_host_accepts_every_widget_at_once() {
    let content = Content {
        markers: (0..MARKERS + 4)
            .map(|index| Marker {
                text: format!("Waypoint {index} 120m"),
                position: [index as f32, 64.0, 0.0],
                death: index == 0,
            })
            .collect(),
        ..Default::default()
    };
    let profile = everything();
    let mut hud = Hud::default();
    let patch = hud
        .update(&scene(&profile, true), content.clone(), &mut measure)
        .unwrap();
    apply(&first(), &patch);
    let widgets = MODULES.iter().filter(|module| module.place.is_some());
    assert_eq!(hud.boxes().len(), widgets.count());
}

#[test]
fn widgets_do_not_overlap_where_they_start() {
    let profile = everything();
    let mut hud = Hud::default();
    hud.update(&scene(&profile, true), Content::default(), &mut measure);
    let boxes = hud.boxes();
    for (index, (left, first)) in boxes.iter().enumerate() {
        for (right, second) in &boxes[index + 1..] {
            let apart = (0..2).any(|axis| {
                first.at[axis] + first.size[axis] <= second.at[axis]
                    || second.at[axis] + second.size[axis] <= first.at[axis]
            });
            assert!(
                apart,
                "{} covers {}",
                MODULES[*left].name, MODULES[*right].name
            );
        }
    }
}

#[test]
fn only_changed_values_are_sent() {
    let profile = Profile::default();
    let mut hud = Hud::default();
    let mut content = Content::default();
    content.text.insert(module!("fps"), vec!["240 FPS".into()]);
    let scene = scene(&profile, false);
    let surface = apply(
        &first(),
        &hud.update(&scene, content.clone(), &mut measure).unwrap(),
    );
    assert_eq!(hud.update(&scene, content.clone(), &mut measure), None);
    content.text.insert(module!("fps"), vec!["239 FPS".into()]);
    let patch = hud.update(&scene, content.clone(), &mut measure).unwrap();
    assert_eq!(patch, r##"{"binding_changes":{"#fps_0":"239 FPS"}}"##);
    apply(&surface, &patch);
}

#[test]
fn widgets_hide_when_off_empty_or_refused_by_the_server() {
    let mut profile = everything();
    let mut hud = Hud::default();
    let mut content = Content::default();
    let shown = |hud: &Hud| -> Vec<&str> {
        hud.boxes()
            .iter()
            .map(|(index, _)| MODULES[*index].id)
            .collect()
    };
    hud.update(&scene(&profile, false), content.clone(), &mut measure);
    assert_eq!(shown(&hud), ["keystrokes"]);
    content.text.insert(module!("ping"), vec!["32 ms".into()]);
    let refuse = Scene {
        refused: &[module!("keystrokes")],
        ..scene(&profile, false)
    };
    hud.update(&refuse, content.clone(), &mut measure);
    assert_eq!(shown(&hud), ["ping"]);
    profile.state_mut(module!("ping")).enabled = false;
    hud.update(&scene(&profile, false), content.clone(), &mut measure);
    assert_eq!(shown(&hud), ["keystrokes"]);
}

#[test]
fn end_anchored_widgets_grow_inward_and_scale_with_their_option() {
    let mut profile = everything();
    let (ping, scale) = module!("ping", "scale");
    profile.state_mut(ping).values[scale] = Value::Number(2.0);
    let mut hud = Hud::default();
    let mut content = Content::default();
    for text in ["9 ms", "1000 ms"] {
        content.text.insert(ping, vec![text.into()]);
        hud.update(&scene(&profile, false), content.clone(), &mut measure);
        let rect = hud
            .boxes()
            .iter()
            .find(|(index, _)| *index == ping)
            .unwrap()
            .1;
        assert_eq!(rect.size[0], (measure(text) + 8.0) * 2.0);
        assert_eq!(rect.at[0] + rect.size[0], SCREEN[0] - 4.0);
    }
}

#[test]
fn server_text_is_cleaned_and_bounded() {
    let profile = everything();
    let mut hud = Hud::default();
    let content = Content {
        sidebar: Some(Sidebar {
            title: "a\nb\u{7}".into(),
            rows: (0..40).map(|row| ("\u{e9}".repeat(400), row)).collect(),
        }),
        ..Default::default()
    };
    let patch = hud
        .update(&scene(&profile, false), content.clone(), &mut measure)
        .unwrap();
    apply(&first(), &patch);
    assert!(patch.contains(r##""#sidebar_title":"ab""##));
}

#[test]
fn a_changed_widget_and_a_resized_screen_equal_a_fresh_layout() {
    let mut profile = everything();
    let mut hud = Hud::default();
    let mut content = Content::default();
    content.text.insert(module!("fps"), vec!["9 FPS".into()]);
    content.text.insert(module!("ping"), vec!["9 ms".into()]);
    content.text.insert(module!("cps"), vec!["0 CPS".into()]);
    let opening = hud.surface(&scene(&profile, false), content.clone(), &mut measure);
    let mut surface: Surface = serde_json::from_str(&opening).unwrap();
    surface.validate_hud().unwrap();
    content.text.insert(module!("fps"), vec!["1000 FPS".into()]);
    content.text.insert(module!("ping"), vec!["1000 ms".into()]);
    content.text.remove(&module!("cps"));
    profile.state_mut(module!("keystrokes")).enabled = false;
    let resized = Scene {
        screen: [800.0, 450.0],
        ..scene(&profile, false)
    };
    for scene in [scene(&profile, false), resized] {
        let patch = hud.update(&scene, content.clone(), &mut measure).unwrap();
        surface = apply(&surface, &patch);
        let mut fresh = Hud::default();
        fresh.update(&scene, content.clone(), &mut measure);
        let sorted = |hud: &Hud| {
            let mut boxes = hud.boxes().to_vec();
            boxes.sort_by_key(|(module, _)| *module);
            boxes
        };
        assert_eq!(sorted(&hud), sorted(&fresh));
        for (name, value) in &fresh.sent {
            let kept: SurfaceValue = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(surface.bindings.get(name), Some(&kept), "{name}");
        }
    }
}

#[test]
fn widgets_are_laid_out_again_once_the_font_can_be_measured() {
    let profile = everything();
    let mut hud = Hud::default();
    let mut content = Content::default();
    content.text.insert(module!("fps"), vec!["9 FPS".into()]);
    let scene = scene(&profile, false);
    hud.surface(&scene, content.clone(), &mut |_| 0.0);
    hud.update(&scene, content.clone(), &mut measure);
    let mut fresh = Hud::default();
    fresh.update(&scene, content, &mut measure);
    assert_eq!(hud.boxes(), fresh.boxes());
}
