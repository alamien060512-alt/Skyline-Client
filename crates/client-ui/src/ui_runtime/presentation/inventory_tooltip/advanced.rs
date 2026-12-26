//! The extra lines of advanced tooltips, as Java's F3+H adds them below an item's own.

use super::TooltipLine;
use protocol::NetworkItemStack;

/// The fallback colour of the `§8` (dark grey) format code.
const COLOR: [u8; 4] = [85, 85, 85, 255];

/// Remaining durability of a worn item, then its identifier with any variant.
pub(in super::super) fn lines(
    stack: &NetworkItemStack,
    identifier: Option<&str>,
    maximum: Option<u32>,
) -> Vec<TooltipLine> {
    let mut lines = Vec::new();
    let damage = protocol::item_stack_damage(stack).filter(|damage| *damage > 0);
    if let (Some(maximum), Some(damage)) = (maximum.filter(|maximum| *maximum > 0), damage) {
        let left = maximum.saturating_sub(damage);
        lines.push(format!("Durability: {left} / {maximum}"));
    }
    if let Some(identifier) = identifier {
        lines.push(match stack.metadata {
            0 => identifier.to_owned(),
            variant => format!("{identifier}:{variant}"),
        });
    }
    lines
        .into_iter()
        .map(|text| TooltipLine { text, color: COLOR })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worn_items_show_what_is_left_and_every_item_its_identifier() {
        let mut stack = NetworkItemStack::default();
        let text = |stack: &NetworkItemStack, maximum| {
            lines(stack, Some("example:tool"), maximum)
                .into_iter()
                .map(|line| line.text)
                .collect::<Vec<_>>()
        };
        assert_eq!(text(&stack, Some(250)), ["example:tool"]);
        // Item user data: a marked compound with the int tag `Damage`.
        let mut extra = vec![0xff, 0xff, 1, 10, 0, 0, 3, 6, 0];
        extra.extend_from_slice(b"Damage");
        extra.extend_from_slice(&[37, 0, 0, 0, 0]);
        extra.extend_from_slice(&[0; 8]);
        stack.extra_data = extra.into();
        assert_eq!(
            text(&stack, Some(250)),
            ["Durability: 213 / 250", "example:tool"]
        );
        assert_eq!(text(&stack, None), ["example:tool"]);
        stack.metadata = 3;
        assert_eq!(text(&stack, None), ["example:tool:3"]);
        assert!(lines(&NetworkItemStack::default(), None, Some(250)).is_empty());
    }
}
