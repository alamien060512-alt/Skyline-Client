//! Geometry regressions for home windows and GUI scales without installed assets.

use super::*;
use crate::theme::GUI_PIXELS_PER_REM;
use ui::DpiScale;
use ui_engine::text_metrics::TextMetrics;

/// A title fixture with a chosen aspect ratio.
fn title(width: u16, height: u16) -> IconRef {
    IconRef {
        color_mask: None,
        page: 18,
        uv: [0, 0, width, height],
        glint: false,
    }
}

/// Checks the header, full action extent and unclipped hit areas at one viewport and text scale.
fn assert_fits(
    size: [f32; 2],
    dpi: f32,
    preference: Option<u8>,
    artwork: Option<IconRef>,
    update_ready: bool,
) {
    let physical = size.map(|value| (value * dpi).round() as u32);
    let metrics = TextMetrics::for_viewport(physical, DpiScale::new(dpi).unwrap(), preference);
    let rem = metrics.scale.get() * ui::FONT_DESIGN_PIXEL_TEXELS as f32 * GUI_PIXELS_PER_REM;
    let mut view = view();
    if update_ready {
        view.updates.ready = Some(launcher::menu::updates::Ready {
            release: update_manifest::build::Build {
                version: launcher::PRODUCT_VERSION.into(),
                number: 2,
                channel: Some(update_manifest::channel::Channel::Beta),
            },
            switching: false,
            writable: true,
            protocol_required: false,
        });
    }
    let mut targets = Vec::new();
    let (scrolls, hits, _) = paint(HashMap::new(), |c| {
        c.metrics = metrics;
        c.rem = rem;
        c.title_artwork = artwork;
        c.capture_focus = true;
        draw(c, &view, size, None).unwrap();
        targets = c.focus_hits.clone();
        assert_eq!(c.rem, rem, "fit scaling must not affect the next group");
        assert_eq!(c.metrics.scale, metrics.scale);
    });
    assert!(scrolls.is_empty(), "home needs no scroll range at {size:?}");
    assert_eq!(hits.len(), 9 + usize::from(update_ready));
    if update_ready {
        assert!(
            hits.iter().any(|(action, _)| *action
                == MenuAction::Update(launcher::menu::updates::Action::Restart))
        );
    }
    for (action, bounds) in targets {
        let visible = hits.iter().find(|(found, _)| *found == action).unwrap().1;
        assert_eq!(visible, bounds, "{action:?} is clipped at {size:?}");
        assert!(bounds.min().x() >= 0.0 && bounds.max().x() <= size[0] + 0.001);
        assert!(bounds.min().y() >= 0.0 && bounds.max().y() <= size[1] + 0.001);
    }
}

#[test]
fn reported_short_window_fits_every_action_without_scrolling() {
    for artwork in [None, Some(title(400, 80)), Some(title(300, 100))] {
        assert_fits([1000.0, 560.0], 1.0, None, artwork, false);
    }
}

#[test]
fn smallest_supported_window_fits_every_action_without_scrolling() {
    for artwork in [None, Some(title(400, 80)), Some(title(300, 100))] {
        assert_fits(ui::MIN_WINDOW_LOGICAL_SIZE, 1.0, None, artwork, false);
    }
}

#[test]
fn fit_survives_compact_breakpoints_and_display_scales() {
    for size in [
        ui::MIN_WINDOW_LOGICAL_SIZE,
        [480.0, 270.0],
        [640.0, 420.0],
        [960.0, 440.0],
        [1000.0, 560.0],
        [1920.0, 1080.0],
    ] {
        for dpi in [0.5, 1.0, 2.0, 4.0, 8.0] {
            let physical = size.map(|value| (value * dpi).round() as u32);
            let desktop = ui::DesktopGuiScale::for_window(physical);
            let preferences = [None, Some(1), Some(2)].into_iter().chain(
                desktop
                    .choices()
                    .map(|choice| Some(desktop.scale_for_offset(choice.offset))),
            );
            for preference in preferences {
                assert_fits(size, dpi, preference, Some(title(300, 100)), false);
            }
        }
    }
}

#[test]
fn every_native_gui_scale_choice_fits_common_window_sizes() {
    for size in [
        [1280.0_f32, 720.0],
        [1366.0, 768.0],
        [1600.0, 900.0],
        [1920.0, 1080.0],
    ] {
        for dpi in [1.0, 1.25, 1.5] {
            let physical = size.map(|value| (value * dpi).round() as u32);
            let desktop = ui::DesktopGuiScale::for_window(physical);
            for choice in desktop.choices() {
                let preference = Some(desktop.scale_for_offset(choice.offset));
                for artwork in [None, Some(title(400, 80)), Some(title(300, 100))] {
                    for update_ready in [false, true] {
                        assert_fits(size, dpi, preference, artwork, update_ready);
                    }
                }
            }
        }
    }
}

#[test]
fn update_notice_fits_without_clipping_or_scrolling() {
    for size in [
        ui::MIN_WINDOW_LOGICAL_SIZE,
        [1000.0, 560.0],
        [1920.0, 1080.0],
    ] {
        for artwork in [None, Some(title(400, 80)), Some(title(300, 100))] {
            for dpi in [1.0, 2.0, 8.0] {
                assert_fits(size, dpi, None, artwork, true);
            }
        }
    }
}

#[test]
fn desktop_home_keeps_account_and_quit_in_opposite_corners() {
    let size = [1920.0, 1080.0];
    let layout = layout::Layout::new(10.0, size, Some(title(400, 80)), false, 5);
    assert_eq!(layout.scale, 1.0);
    assert_eq!(layout.per_row, 5);
    let (_, hits, _) = paint(HashMap::new(), |canvas| {
        canvas.title_artwork = Some(title(400, 80));
        draw(canvas, &view(), size, None).unwrap();
    });
    let bounds = |action| hits.iter().find(|(found, _)| *found == action).unwrap().1;
    let account = bounds(MenuAction::OpenAccounts);
    let quit = bounds(MenuAction::OpenExitDialog);
    assert_eq!(account.min().y(), quit.min().y());
    assert!(account.max().x() < size[0] * 0.5 && quit.min().x() > size[0] * 0.5);
    let friends = bounds(MenuAction::Navigate(MenuScreen::Friends));
    let settings = bounds(MenuAction::Navigate(MenuScreen::Settings));
    assert_eq!(friends.min().y(), settings.min().y());
}
