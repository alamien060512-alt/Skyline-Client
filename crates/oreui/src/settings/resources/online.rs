//! Packs found on Modrinth, under the player's own.

use super::super::super::theme::{self, BODY, TEXT};
use super::super::super::widgets::{self, Variant};
use super::super::Content;
use super::{accordion, actions, caption, command, note};
use launcher::global_resources::{Action, Found, Snapshot};
use launcher::menu::MenuField;
use ui_engine::engine::screen::PaintError;

pub(super) fn draw(content: &mut Content<'_, '_>, snapshot: &Snapshot) -> Result<(), PaintError> {
    let online = &snapshot.online;
    accordion(
        content,
        "Find packs on Modrinth",
        if online.expanded { 1.0 } else { 0.0 },
        command(Action::ToggleOnline),
    )?;
    if !online.expanded {
        return Ok(());
    }
    let [left, right] = content.inset();
    let bounds = [left, content.y, right, content.y + content.canvas.r(4.8)];
    widgets::search_field(
        content.canvas,
        content.view,
        bounds,
        &content.view.pack_query,
        "Search, or paste a link to a pack",
        content.view.field == Some(MenuField::PackQuery),
        Some(command(Action::EditOnlineQuery)),
    )?;
    content.y = bounds[3] + content.canvas.r(0.8);
    actions(
        content,
        &[(
            "Search",
            Variant::Secondary,
            (!online.busy).then_some(command(Action::SearchOnline)),
        )],
    )?;
    content.y += content.canvas.r(1.2);
    if !online.message.is_empty() {
        note(content, &online.message, theme::NEUTRAL80.fill)?;
    }
    for (index, pack) in online.found.iter().enumerate() {
        row(content, pack, index, !online.busy)?;
    }
    Ok(())
}

fn row(
    content: &mut Content<'_, '_>,
    pack: &Found,
    index: usize,
    enabled: bool,
) -> Result<(), PaintError> {
    let [left, right] = content.inset();
    let button = content.canvas.r(12.0).min((right - left) * 0.4);
    let gap = content.canvas.r(1.2);
    let top = content.y;
    widgets::button(
        content.canvas,
        content.view,
        [right - button, top, right, top + content.canvas.r(4.4)],
        Variant::Secondary,
        "Download",
        enabled.then_some(command(Action::Download(index))),
    )?;
    let span = content.span;
    content.span[1] -= button + gap;
    let width = right - left - button - gap;
    content
        .canvas
        .text_line(&pack.title, [left, top], width, BODY, TEXT)?;
    content.y = top + content.canvas.r(BODY.line + 0.2);
    caption(
        content,
        &format!("{} · {} downloads", pack.author, thousands(pack.downloads)),
    )?;
    caption(content, &pack.summary)?;
    content.span = span;
    content.y = content.y.max(top + content.canvas.r(4.4)) + content.canvas.r(0.8);
    Ok(())
}

/// `1234567` as `1,234,567`.
fn thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_are_grouped() {
        for (number, text) in [
            (7, "7"),
            (999, "999"),
            (1_000, "1,000"),
            (1_234_567, "1,234,567"),
        ] {
            assert_eq!(super::thousands(number), text);
        }
    }
}
