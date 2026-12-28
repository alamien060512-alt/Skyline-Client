//! Home geometry: fits the corners, the centred column and the bottom row in the viewport.

use ui::IconRef;

pub(super) const MARGIN: f32 = 1.6;
pub(super) const BUTTON_WIDTH: f32 = 32.0;
pub(super) const BUTTON_HEIGHT: f32 = 4.4;
pub(super) const BUTTON_GAP: f32 = 1.0;
pub(super) const LOGO_GAP: f32 = 2.4;
pub(super) const ITEM_WIDTH: f32 = 14.0;
pub(super) const ITEM_HEIGHT: f32 = 4.0;
pub(super) const ITEM_GAP: f32 = 0.8;
pub(super) const ACCOUNT_WIDTH: f32 = 22.0;
const LOGO_WIDTH: f32 = 44.0;
const LOGO_FALLBACK_HEIGHT: f32 = 6.4;

/// Positions in logical pixels, at the fitted scale.
pub(super) struct Layout {
    pub scale: f32,
    /// The logo's top edge.
    pub top: f32,
    pub logo: [f32; 2],
    /// Utility buttons per row.
    pub per_row: usize,
    pub utilities_bottom: f32,
    pub stacked_footer: bool,
    /// Whether the update notice takes the top right corner.
    pub notice: bool,
}

impl Layout {
    /// Keeps full size unless the column cannot fit between the corners and the footer.
    pub(super) fn new(
        rem: f32,
        size: [f32; 2],
        title: Option<IconRef>,
        notice: bool,
        utilities: usize,
    ) -> Self {
        let ratio = title.map(|icon| {
            f32::from(icon.uv[2] - icon.uv[0]) / f32::from((icon.uv[3] - icon.uv[1]).max(1))
        });
        let fit = |rem: f32| {
            let logo_width = (rem * LOGO_WIDTH).min(size[0] * 0.7);
            let logo_height = ratio.map_or(rem * LOGO_FALLBACK_HEIGHT, |ratio| logo_width / ratio);
            let per_row = (((size[0] - rem * ITEM_GAP) / (rem * (ITEM_WIDTH + ITEM_GAP))) as usize)
                .clamp(1, utilities.max(1));
            // Narrow windows keep at least two across, shrinking the buttons instead.
            let per_row = per_row.max(utilities.min(2));
            let rows = utilities.div_ceil(per_row) as f32;
            let stacked = size[0] < rem * 90.0;
            let header = if notice {
                super::super::updates::header_height(rem, size, logo_width)
            } else {
                0.0
            };
            let top_bar = (rem * (MARGIN + ITEM_HEIGHT + MARGIN)).max(header);
            let footer = rem * (MARGIN * 0.5 + if stacked { 3.2 } else { 1.6 } + ITEM_GAP);
            let row = rem * (rows * ITEM_HEIGHT + (rows - 1.0) * ITEM_GAP);
            let column = logo_height + rem * (LOGO_GAP + 2.0 * BUTTON_HEIGHT + BUTTON_GAP);
            let needed = top_bar + column + rem * ITEM_GAP + row + footer;
            (
                needed,
                top_bar,
                column,
                row,
                footer,
                logo_width,
                logo_height,
                per_row,
                stacked,
            )
        };
        let needed = fit(rem).0;
        // Everything but the update notice's header shrinks in proportion, so step down until
        // the column fits.
        let mut scale = (size[1] / needed).min(1.0);
        for _ in 0..8 {
            let now = fit(rem * scale).0;
            if now <= size[1] {
                break;
            }
            scale *= size[1] / now;
        }
        let (_, top_bar, column, row, footer, logo_width, logo_height, per_row, stacked_footer) =
            fit(rem * scale);
        let utilities_bottom = size[1] - footer;
        let free = utilities_bottom - row - rem * scale * ITEM_GAP - top_bar - column;
        Self {
            scale,
            top: top_bar + free.max(0.0) * 0.45,
            logo: [logo_width, logo_height],
            per_row,
            utilities_bottom,
            stacked_footer,
            notice,
        }
    }
}
