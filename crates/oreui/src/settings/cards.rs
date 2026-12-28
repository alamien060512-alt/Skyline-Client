//! On/off settings as a grid of cards, each with its state on a bar along the bottom.

use super::{
    BODY, Bounds, CAPTION, Content, EDGE, MenuAction, PaintError, SettingId, SettingKind, TEXT,
    TEXT_DIMMER, theme,
};
use crate::icons::Icon;

const MIN_WIDTH: f32 = 22.0;
const MAX_COLUMNS: usize = 3;
const GAP: f32 = 0.8;
/// The strip above the title that holds the reset and favorite tools.
const TOOLS: f32 = 3.2;
const BAR: f32 = 3.2;
const PAD: f32 = 1.2;
const ENABLED: theme::Rgba = [34, 158, 92, 255];
const DISABLED: theme::Rgba = [168, 33, 66, 255];

/// One card's translated text and state.
struct Card {
    id: SettingId,
    title: String,
    description: String,
    on: bool,
}

impl Content<'_, '_> {
    /// Whether `id` is drawn as a card: a plain switch with nothing overriding it.
    pub(super) fn is_card(&self, id: SettingId) -> bool {
        !self.canvas.appearance.is_classic()
            && id != SettingId::FullScreen
            && !(id == SettingId::Vsync && self.view.vsync.forced.is_some())
            && matches!(id.definition().kind, SettingKind::Toggle)
    }

    /// Draws `ids`, all cards, in as many columns as fit.
    pub(super) fn cards(&mut self, ids: &[SettingId]) -> Result<(), PaintError> {
        if ids.is_empty() {
            return Ok(());
        }
        let gap = self.canvas.r(GAP);
        let [left, right] = [self.span[0] + gap, self.span[1] - gap];
        let columns = (((right - left + gap) / (self.canvas.r(MIN_WIDTH) + gap)) as usize)
            .clamp(1, MAX_COLUMNS);
        let width = (right - left - gap * (columns - 1) as f32) / columns as f32;
        let text_width = (width - self.canvas.r(PAD) * 2.0).max(1.0);
        for row in ids.chunks(columns) {
            let cards: Vec<Card> = row
                .iter()
                .map(|&id| {
                    let (title, description) = self.option_text(id);
                    Card {
                        id,
                        title,
                        description,
                        on: self.view.settings_options.get(id.index()) != 0,
                    }
                })
                .collect();
            let mut height = 0.0_f32;
            for card in &cards {
                let mut text = self
                    .canvas
                    .measure_height(&card.title, text_width, BODY)?
                    .max(self.canvas.r(BODY.line));
                if !card.description.is_empty() {
                    text += self
                        .canvas
                        .measure_height(&card.description, text_width, CAPTION)?
                        .max(self.canvas.r(CAPTION.line));
                }
                height = height.max(text + self.canvas.r(TOOLS + PAD + BAR + PAD));
            }
            let top = self.y + gap;
            for (column, card) in cards.iter().enumerate() {
                let x = left + column as f32 * (width + gap);
                self.card([x, top, x + width, top + height], card)?;
            }
            self.y = top + height;
        }
        self.y += gap;
        Ok(())
    }

    fn card(&mut self, b: Bounds, card: &Card) -> Result<(), PaintError> {
        let value = i32::from(card.on);
        let action = MenuAction::SettingsOption(card.id.index() as u16, 1 - value);
        let state = self.canvas.switch_interaction(self.view, Some(action));
        let border = if state.focused {
            theme::OUTLINE
        } else if state.hovered {
            theme::PRIMARY_ROLE.fill
        } else {
            theme::BORDER
        };
        let fill = if state.pressed {
            theme::NEUTRAL80.pressed
        } else {
            theme::NEUTRAL80.fill
        };
        self.canvas
            .rounded_box(b, theme::PANEL_RADIUS, border, fill)?;
        let pad = self.canvas.r(PAD);
        let width = (b[2] - b[0] - pad * 2.0).max(1.0);
        let top = b[1] + self.canvas.r(TOOLS);
        let title = self
            .canvas
            .centered_wrapped_text(&card.title, [b[0] + pad, top], width, BODY, TEXT)?
            .max(self.canvas.r(BODY.line));
        if !card.description.is_empty() {
            self.canvas.centered_wrapped_text(
                &card.description,
                [b[0] + pad, top + title],
                width,
                CAPTION,
                TEXT_DIMMER,
            )?;
        }
        let edge = self.canvas.r(EDGE);
        let inset = edge + self.canvas.r(0.4);
        let bar = [
            b[0] + inset,
            b[3] - inset - self.canvas.r(BAR),
            b[2] - inset,
            b[3] - inset,
        ];
        let (label, colour) = if card.on {
            ("ENABLED", ENABLED)
        } else {
            ("DISABLED", DISABLED)
        };
        self.canvas.rounded(bar, theme::BUTTON_RADIUS, colour)?;
        let label = self.word(label);
        self.canvas
            .text_centred(&label, bar, CAPTION, TEXT, false)?;
        // Below the tools, so neither takes the other's clicks.
        self.canvas.hit(action, [b[0], top, b[2], b[3]])?;
        self.card_tools(b, card.id, action)
    }

    /// The favorite star at the top right and, for a changed setting, reset at the top left.
    fn card_tools(
        &mut self,
        b: Bounds,
        id: SettingId,
        action: MenuAction,
    ) -> Result<(), PaintError> {
        let side = self.canvas.r(TOOLS);
        let favorite = MenuAction::SettingsFavorite(id);
        let reset = MenuAction::SettingsResetOption(id);
        let saved = self.view.settings_options.favorite(id);
        let [x0, y0, x1, y1] = self.canvas.clipped(b);
        let hovered = self
            .view
            .settings
            .pointer
            .is_some_and(|[x, y]| x >= x0 && x < x1 && y >= y0 && y < y1);
        let focused = self.view.navigation_focus_visible
            && self
                .view
                .focused_action
                .is_some_and(|focus| [action, favorite, reset].contains(&focus));
        let star = [b[2] - side, b[1], b[2], b[1] + side];
        self.canvas.focus_target(favorite, b)?;
        if saved || hovered || focused || self.view.touch_input {
            self.canvas.pointer_hit(favorite, star)?;
            let icon = if saved { Icon::StarFilled } else { Icon::Star };
            self.tool(star, favorite, icon)?;
        }
        if self.modified(id) {
            let slot = [b[0], b[1], b[0] + side, b[1] + side];
            self.canvas.hit(reset, slot)?;
            self.tool(slot, reset, Icon::Reload)?;
        }
        Ok(())
    }
}
