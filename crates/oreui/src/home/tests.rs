use super::super::review_tests::paint;
use std::collections::HashMap;
use ui::UiVisual;
use {
    super::*,
    launcher::menu::{MenuAction, MenuScreen, MenuView},
    ui::IconRef,
};

mod fit;

/// A signed-in home view with a stable identity and no downloaded artwork.
fn view() -> MenuView {
    let mut view = MenuView::new(true, "Fallback".into());
    view.auth_state = launcher::menu::auth::AuthState::Authenticated;
    view.feeds.profile.gamertag = "ActualPlayer".into();
    view
}

/// Returns `node`'s top-left corner in screen space by adding every ancestor's offset.
fn screen_origin(nodes: &[ui::UiNode], node: &ui::UiNode) -> [f32; 2] {
    let mut point = [node.bounds().min().x(), node.bounds().min().y()];
    let mut parent = node.parent();
    while let Some(id) = parent {
        let ancestor = nodes.iter().find(|candidate| candidate.id() == id).unwrap();
        point[0] += ancestor.bounds().min().x();
        point[1] += ancestor.bounds().min().y();
        parent = ancestor.parent();
    }
    point
}

#[test]
fn marketplace_browsing_is_hidden_with_or_without_an_account() {
    for auth in [
        launcher::menu::auth::AuthState::SignedOut,
        launcher::menu::auth::AuthState::Authenticated,
    ] {
        let mut view = view();
        view.auth_state = auth;
        for size in [[1280.0, 720.0], [480.0, 340.0]] {
            let (_, hits, nodes) = paint(HashMap::new(), |canvas| {
                draw(canvas, &view, size, None).unwrap();
            });
            assert!(
                !hits
                    .iter()
                    .any(|(action, _)| matches!(action, MenuAction::Mods(_)))
            );
            let text = nodes
                .iter()
                .filter_map(|node| match node.visual() {
                    UiVisual::Text { layout, .. } => Some(
                        layout
                            .glyphs()
                            .iter()
                            .map(|glyph| glyph.codepoint)
                            .collect::<String>(),
                    ),
                    _ => None,
                })
                .collect::<String>();
            assert!(!text.to_ascii_lowercase().contains("marketplace"));
            assert!(
                hits.iter()
                    .any(|(action, _)| *action == MenuAction::Navigate(MenuScreen::Settings))
            );
        }
    }
}

#[test]
fn brand_sits_above_the_buttons_and_the_footer_names_game_and_protocol() {
    let view = view();
    let (_, hits, nodes) = paint(HashMap::new(), |c| {
        c.title_artwork = Some(IconRef {
            color_mask: None,
            page: 18,
            uv: [0, 0, 400, 80],
            glint: false,
        });
        draw(c, &view, [1280.0, 720.0], None).unwrap();
    });
    let logo = nodes
        .iter()
        .find(|node| {
            matches!(
                node.visual(),
                UiVisual::Sprite {
                    texture_page: 18,
                    ..
                }
            )
        })
        .unwrap();
    for screen in [MenuScreen::Play, MenuScreen::Servers] {
        let action = MenuAction::Navigate(screen);
        let button = hits.iter().find(|(found, _)| *found == action).unwrap().1;
        assert!(logo.bounds().max().y() < button.min().y());
        assert!((button.min().x() + button.max().x() - 1280.0).abs() < 0.5);
    }
    let text = nodes
        .iter()
        .filter_map(|node| match node.visual() {
            UiVisual::Text { layout, .. } => Some(
                layout
                    .glyphs()
                    .iter()
                    .map(|g| g.codepoint)
                    .collect::<String>(),
            ),
            _ => None,
        })
        .collect::<String>()
        .replace(' ', "");
    assert!(text.contains(&format!(
        "{}{}",
        launcher::PRODUCT_NAME,
        launcher::PRODUCT_VERSION
    )));
    assert!(text.contains(&format!(
        "Minecraft{}/Protocol{}",
        protocol::GAME_VERSION,
        protocol::PROTOCOL_VERSION
    )));
}

#[test]
fn compact_and_short_home_keep_all_actions_reachable() {
    let view = view();
    for size in [[480.0, 640.0], [480.0, 340.0], [960.0, 340.0]] {
        let mut targets = Vec::new();
        let (scrolls, _, _) = paint(HashMap::new(), |c| {
            c.capture_focus = true;
            draw(c, &view, size, None).unwrap();
            targets = c.focus_hits.clone();
        });
        assert!(scrolls.is_empty(), "home actions fit without scrolling");
        for action in [
            MenuAction::Navigate(MenuScreen::Play),
            MenuAction::Navigate(MenuScreen::Servers),
            MenuAction::Navigate(MenuScreen::Settings),
            MenuAction::Navigate(MenuScreen::Social),
            MenuAction::Navigate(MenuScreen::DressingRoom),
            MenuAction::OpenAccounts,
            MenuAction::Navigate(MenuScreen::Friends),
            MenuAction::Navigate(MenuScreen::Inbox),
            MenuAction::OpenExitDialog,
        ] {
            let target = targets
                .iter()
                .find(|(found, _)| *found == action)
                .unwrap()
                .1;
            let (_, hits, _) = paint(HashMap::new(), |c| {
                draw(c, &view, size, None).unwrap();
            });
            let bounds = hits
                .iter()
                .find(|(found, _)| *found == action)
                .unwrap_or_else(|| panic!("missing {action:?} at {size:?}; hits: {hits:?}"))
                .1;
            assert_eq!(bounds, target, "{action:?} must be fully visible");
            assert!(bounds.min().y() >= 0.0 && bounds.max().y() <= size[1]);
            assert!(bounds.min().x() >= 0.0 && bounds.max().x() <= size[0]);
            for (i, (_, a)) in hits.iter().enumerate() {
                for (_, b) in &hits[i + 1..] {
                    assert!(
                        a.max().x() <= b.min().x()
                            || b.max().x() <= a.min().x()
                            || a.max().y() <= b.min().y()
                            || b.max().y() <= a.min().y()
                    );
                }
            }
        }
    }
}

#[test]
fn signed_out_home_has_a_direct_sign_in_action() {
    let mut view = view();
    view.auth_state = launcher::menu::auth::AuthState::SignedOut;
    let (_, hits, _) = paint(HashMap::new(), |c| {
        draw(c, &view, [1280.0, 720.0], None).unwrap();
    });
    assert!(
        hits.iter()
            .any(|(action, _)| *action == MenuAction::StartSignIn)
    );
    let signin = hits
        .iter()
        .find(|(action, _)| *action == MenuAction::StartSignIn)
        .unwrap()
        .1;
    let play = hits
        .iter()
        .find(|(action, _)| *action == MenuAction::Navigate(MenuScreen::Play))
        .unwrap()
        .1;
    assert!(signin.max().y() < play.min().y() && signin.max().x() < play.min().x());
    assert!(
        hits.iter()
            .any(|(action, _)| *action == MenuAction::Navigate(MenuScreen::Play))
    );

    view.feeds
        .accounts
        .push(launcher::accounts::AccountProfile {
            id: "1".into(),
            gamertag: "Saved player".into(),
            picture_path: None,
        });
    let (_, saved_hits, _) = paint(HashMap::new(), |c| {
        draw(c, &view, [1280.0, 720.0], None).unwrap();
    });
    assert!(
        saved_hits
            .iter()
            .any(|(action, _)| *action == MenuAction::OpenAccounts)
    );
}

#[test]
fn update_ready_notice_leaves_quit_and_play_reachable() {
    let mut view = view();
    view.updates.ready = Some(launcher::menu::updates::Ready {
        release: update_manifest::build::Build {
            version: "2.0.0".into(),
            number: 2,
            channel: Some(update_manifest::channel::Channel::Beta),
        },
        switching: false,
        writable: true,
        protocol_required: false,
    });
    let (_, hits, nodes) = paint(HashMap::new(), |canvas| {
        draw(canvas, &view, [1280.0, 720.0], None).unwrap();
    });
    assert!(
        hits.iter()
            .any(|(action, _)| *action == MenuAction::OpenExitDialog)
    );
    assert!(
        hits.iter()
            .any(|(action, _)| *action == MenuAction::Navigate(MenuScreen::Play))
    );
    let text = nodes
        .iter()
        .filter_map(|node| match node.visual() {
            UiVisual::Text { layout, .. } => Some(
                layout
                    .glyphs()
                    .iter()
                    .map(|glyph| glyph.codepoint)
                    .collect::<String>(),
            ),
            _ => None,
        })
        .collect::<String>()
        .replace(' ', "");
    assert!(text.contains("Updateavailable"));
    assert!(
        hits.iter()
            .any(|(action, _)| *action
                == MenuAction::Update(launcher::menu::updates::Action::Restart))
    );
    assert!(
        !hits.iter().any(
            |(action, _)| *action == MenuAction::Update(launcher::menu::updates::Action::Later)
        )
    );
}

#[test]
fn every_main_and_bottom_button_paints_the_same_idle_face() {
    let view = view();
    let (_, hits, nodes) = paint(HashMap::new(), |c| {
        draw(c, &view, [1280.0, 720.0], None).unwrap();
    });
    let visible_fills = |screen| {
        let action = MenuAction::Navigate(screen);
        let area = hits.iter().find(|(found, _)| *found == action).unwrap().1;
        let mut fills = nodes
            .iter()
            .filter_map(|node| match node.visual() {
                UiVisual::Solid { color, .. } if color[3] > 0 => {
                    let [x, y] = screen_origin(&nodes, node);
                    let inside = x >= area.min().x() - 0.5
                        && y >= area.min().y() - 0.5
                        && x + node.bounds().width() <= area.max().x() + 0.5
                        && y + node.bounds().height() <= area.max().y() + 0.5;
                    inside.then_some(*color)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        fills.sort_unstable();
        fills.dedup();
        fills
    };
    let servers = visible_fills(MenuScreen::Servers);
    assert!(!servers.is_empty());
    for screen in [MenuScreen::Play, MenuScreen::Social, MenuScreen::Settings] {
        assert_eq!(visible_fills(screen), servers);
    }
}
