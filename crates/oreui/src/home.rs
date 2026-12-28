//! A quiet home: the logo and the ways into a game in the middle, everything else at the edges.

mod classic;
mod layout;
#[cfg(test)]
mod tests;

use super::{
    CharacterPreview, focus,
    icons::{self, Icon},
    motion::Kind,
    paint::{Bounds, Canvas},
    theme::{
        BUTTON_RADIUS, CAPTION, EDGE, OUTLINE, PRIMARY_ROLE, Rgba, SECONDARY_BUTTON, TEXT,
        TEXT_DIMMEST, Type,
    },
};
use launcher::menu::{MenuAction, MenuScreen, MenuView, auth::AuthState, view::SettingsFocusAxis};
use ui::IconRef;
use ui_engine::engine::screen::PaintError;

/// Glass faces over the panorama: idle, hovered and pressed.
const GLASS: [Rgba; 3] = [[20, 28, 38, 170], [54, 72, 92, 210], [14, 20, 28, 200]];
const GLASS_EDGE: Rgba = [255, 255, 255, 56];
const SHADE: Rgba = [0, 0, 0, 110];

pub(super) fn draw(
    canvas: &mut Canvas<'_>,
    view: &MenuView,
    size: [f32; 2],
    portrait: Option<IconRef>,
) -> Result<Option<CharacterPreview>, PaintError> {
    if canvas.appearance.is_classic() {
        return classic::draw(canvas, view, size, portrait);
    }
    let layout = layout::Layout::new(
        canvas.rem,
        size,
        canvas.title_artwork,
        super::updates::available(view),
        utilities(view).len(),
    );
    canvas.with_scale(layout.scale, |canvas| {
        draw_layout(canvas, view, size, portrait, &layout)
    })?;
    super::updates::notice(canvas, view, size)?;
    Ok(None)
}

/// The secondary destinations along the bottom edge.
fn utilities(view: &MenuView) -> Vec<(String, MenuScreen)> {
    let friends = if view.friends.is_empty() {
        "Friends".to_owned()
    } else {
        format!("Friends ({})", view.friends.len())
    };
    let unread = view.feeds.home.inbox_unread;
    let inbox = match unread {
        0 => "Inbox".to_owned(),
        1..=99 => format!("Inbox ({unread})"),
        _ => "Inbox (99+)".to_owned(),
    };
    let mut items = vec![
        ("Realms".to_owned(), MenuScreen::Social),
        (friends, MenuScreen::Friends),
        (inbox, MenuScreen::Inbox),
        ("Dressing Room".to_owned(), MenuScreen::DressingRoom),
        ("Settings".to_owned(), MenuScreen::Settings),
    ];
    if view.replays.available {
        items.push(("Replays".to_owned(), MenuScreen::Replays));
    }
    items
}

/// Draws the home screen at the fitted scale.
fn draw_layout(
    canvas: &mut Canvas<'_>,
    view: &MenuView,
    size: [f32; 2],
    portrait: Option<IconRef>,
    layout: &layout::Layout,
) -> Result<(), PaintError> {
    canvas.overlay(size, SHADE)?;
    let screen =
        canvas.begin_focus_region(focus::SCREEN, [0.0, 0.0, size[0], size[1]], None, true)?;
    canvas.focus_delegate(Some(MenuAction::Navigate(MenuScreen::Play)), None);
    let centre = size[0] * 0.5;
    let logo = [
        centre - layout.logo[0] * 0.5,
        layout.top,
        centre + layout.logo[0] * 0.5,
        layout.top + layout.logo[1],
    ];
    if let Some(icon) = canvas.title_artwork {
        canvas.icon_ref(icon, logo)?;
    } else {
        canvas.text_centred(
            launcher::PRODUCT_NAME,
            logo,
            super::theme::HEADER3,
            TEXT,
            false,
        )?;
    }
    main_buttons(canvas, view, size, logo[3])?;
    utility_row(canvas, view, size, layout)?;
    corners(canvas, view, size, portrait, layout)?;
    footer(canvas, size, layout)?;
    canvas.end_focus_region(screen);
    Ok(())
}

/// The two ways into a game, stacked under the logo.
fn main_buttons(
    canvas: &mut Canvas<'_>,
    view: &MenuView,
    size: [f32; 2],
    logo_bottom: f32,
) -> Result<(), PaintError> {
    let width = canvas.r(layout::BUTTON_WIDTH).min(size[0] * 0.9);
    let left = (size[0] - width) * 0.5;
    let height = canvas.r(layout::BUTTON_HEIGHT);
    let mut y = logo_bottom + canvas.r(layout::LOGO_GAP);
    let area = [
        left,
        y,
        left + width,
        y + height * 2.0 + canvas.r(layout::BUTTON_GAP),
    ];
    let content = canvas.begin_focus_region(
        focus::CONTENT,
        area,
        Some(SettingsFocusAxis::Vertical),
        true,
    )?;
    canvas.focus_delegate(Some(MenuAction::Navigate(MenuScreen::Play)), None);
    for (label, screen) in [("Play", MenuScreen::Play), ("Servers", MenuScreen::Servers)] {
        let bounds = [left, y, left + width, y + height];
        glass(canvas, view, bounds, MenuAction::Navigate(screen))?;
        canvas.text_centred(label, bounds, SECONDARY_BUTTON, TEXT, false)?;
        y += height + canvas.r(layout::BUTTON_GAP);
    }
    canvas.end_focus_region(content);
    Ok(())
}

/// The centred row of secondary destinations, wrapping when the window is narrow.
fn utility_row(
    canvas: &mut Canvas<'_>,
    view: &MenuView,
    size: [f32; 2],
    layout: &layout::Layout,
) -> Result<(), PaintError> {
    let items = utilities(view);
    let gap = canvas.r(layout::ITEM_GAP);
    let height = canvas.r(layout::ITEM_HEIGHT);
    let width = canvas
        .r(layout::ITEM_WIDTH)
        .min((size[0] - gap * (layout.per_row + 1) as f32) / layout.per_row as f32);
    let rows = items.len().div_ceil(layout.per_row);
    let top = layout.utilities_bottom - rows as f32 * (height + gap) + gap;
    let region = canvas.begin_focus_region(
        focus::DETAIL,
        [0.0, top, size[0], layout.utilities_bottom],
        None,
        true,
    )?;
    for (row, chunk) in items.chunks(layout.per_row).enumerate() {
        let span = chunk.len() as f32 * (width + gap) - gap;
        let mut x = (size[0] - span) * 0.5;
        let y = top + row as f32 * (height + gap);
        for (label, screen) in chunk {
            let bounds = [x, y, x + width, y + height];
            glass(canvas, view, bounds, MenuAction::Navigate(*screen))?;
            canvas.text_centred(label, bounds, CAPTION, TEXT, false)?;
            x += width + gap;
        }
    }
    canvas.end_focus_region(region);
    Ok(())
}

/// The account at the top left and Quit at the top right.
fn corners(
    canvas: &mut Canvas<'_>,
    view: &MenuView,
    size: [f32; 2],
    portrait: Option<IconRef>,
    layout: &layout::Layout,
) -> Result<(), PaintError> {
    let margin = canvas.r(layout::MARGIN);
    let side = canvas.r(layout::ITEM_HEIGHT);
    let account_width = canvas.r(layout::ACCOUNT_WIDTH).min(size[0] * 0.55);
    let account = [margin, margin, margin + account_width, margin + side];
    // The update notice owns the top right corner while it shows.
    let quit_left = if layout.notice {
        account[2] + canvas.r(layout::ITEM_GAP)
    } else {
        size[0] - margin - side
    };
    let quit = [quit_left, margin, quit_left + side, margin + side];
    let region = canvas.begin_focus_region(
        focus::HEADER,
        [0.0, 0.0, size[0], margin + side],
        None,
        true,
    )?;
    account_button(canvas, view, account, portrait)?;
    glass(canvas, view, quit, MenuAction::OpenExitDialog)?;
    icons::draw_centred(canvas, Icon::Cross, quit, TEXT)?;
    canvas.end_focus_region(region);
    Ok(())
}

/// The account picture beside the player's name, or the way to sign in.
fn account_button(
    canvas: &mut Canvas<'_>,
    view: &MenuView,
    b: Bounds,
    portrait: Option<IconRef>,
) -> Result<(), PaintError> {
    let action = match view.auth_state {
        AuthState::SignedOut | AuthState::Failed(_) => view.sign_in_action(),
        _ => MenuAction::OpenAccounts,
    };
    glass(canvas, view, b, action)?;
    let label = match view.auth_state {
        AuthState::SignedOut | AuthState::Failed(_) => "Sign in",
        AuthState::Checking => "Signing in...",
        _ => launcher::menu::profile::current_name(view),
    };
    let size = canvas.r(2.4);
    let x = b[0] + canvas.r(1.0);
    let y = (b[1] + b[3] - size) * 0.5;
    if let Some(icon) = launcher::menu::profile::current_picture(view)
        .and_then(|path| canvas.artwork?.get(path).copied())
        .or(portrait)
    {
        canvas.icon_ref(icon, [x, y, x + size, y + size])?;
    } else {
        icons::draw_centred(canvas, Icon::Player, [x, y, x + size, y + size], TEXT)?;
    }
    canvas.text_line_vertically_centred(
        label,
        [x + size + canvas.r(0.8), b[1], b[2] - canvas.r(0.8), b[3]],
        SECONDARY_BUTTON,
        TEXT,
    )
}

/// A translucent rounded face that lights up under the pointer; registers `action`.
fn glass(
    canvas: &mut Canvas<'_>,
    view: &MenuView,
    b: Bounds,
    action: MenuAction,
) -> Result<(), PaintError> {
    let state = canvas.interaction(view, Some(action));
    let motion = canvas.feedback(state, true, false, Kind::Button);
    let edge = if motion.focus > 0.0 {
        OUTLINE
    } else if motion.hover > 0.0 {
        PRIMARY_ROLE.fill
    } else {
        GLASS_EDGE
    };
    canvas.rounded(b, BUTTON_RADIUS, edge)?;
    let line = canvas.r(EDGE);
    canvas.rounded(
        [b[0] + line, b[1] + line, b[2] - line, b[3] - line],
        BUTTON_RADIUS - EDGE,
        motion.color(GLASS[0], GLASS[1], GLASS[2]),
    )?;
    canvas.hit(action, b)
}

/// The versions at the bottom left and the disclaimer at the bottom right.
fn footer(
    canvas: &mut Canvas<'_>,
    size: [f32; 2],
    layout: &layout::Layout,
) -> Result<(), PaintError> {
    let style = Type {
        size: 1.1,
        line: 1.6,
        ..CAPTION
    };
    let versions = format!(
        "{} {}  /  Minecraft {} / Protocol {}",
        launcher::PRODUCT_NAME,
        launcher::PRODUCT_VERSION,
        protocol::GAME_VERSION,
        protocol::PROTOCOL_VERSION
    );
    let disclaimer = "Not an official Minecraft product";
    let margin = canvas.r(layout::MARGIN);
    let line = canvas.r(style.line);
    let bottom = size[1] - margin * 0.5;
    if layout.stacked_footer {
        let middle = bottom - line;
        canvas.text_centred(
            &versions,
            [0.0, middle - line, size[0], middle],
            style,
            TEXT_DIMMEST,
            false,
        )?;
        canvas.text_centred(
            disclaimer,
            [0.0, middle, size[0], bottom],
            style,
            TEXT_DIMMEST,
            false,
        )
    } else {
        let top = bottom - line;
        canvas.text_line(&versions, [margin, top], size[0] * 0.6, style, TEXT_DIMMEST)?;
        let width = canvas.measure(disclaimer, style)?;
        canvas.text_line(
            disclaimer,
            [size[0] - margin - width, top],
            width,
            style,
            TEXT_DIMMEST,
        )?;
        Ok(())
    }
}
