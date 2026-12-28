//! The previous palette, restored when the player chooses classic menus.

use super::*;
const NEUTRAL_CLASSIC: Role = Role {
    fill: rgb(0x48494a),
    hovered: rgb(0x58585a),
    pressed: rgb(0x313233),
    text: TEXT,
    shadow: rgb(0x313233),
    border: BORDER,
    specular: [white(51), white(26)],
    specular_hovered: [white(51), white(26)],
};
const NEUTRAL20_CLASSIC: Role = Role {
    fill: rgb(0xe6e8eb),
    hovered: rgb(0xf4f6f9),
    pressed: rgb(0xd0d1d4),
    text: TEXT_DARK,
    shadow: rgb(0xb1b2b5),
    border: BORDER,
    specular: [white(255), white(51)],
    specular_hovered: [white(255), white(51)],
};
const NEUTRAL80_CLASSIC: Role = Role {
    fill: rgb(0x313233),
    hovered: rgb(0x48494a),
    pressed: rgb(0x242425),
    text: TEXT,
    shadow: rgb(0x242425),
    border: BORDER,
    specular: [white(26), black(102)],
    specular_hovered: [white(26), black(102)],
};
const PRIMARY_ROLE_CLASSIC: Role = Role {
    fill: rgb(0x3c8527),
    hovered: rgb(0x2a641c),
    pressed: rgb(0x1d4d13),
    text: TEXT,
    shadow: rgb(0x1d4d13),
    border: BORDER,
    specular: [white(51), white(26)],
    specular_hovered: [white(102), white(77)],
};
const SECONDARY_CLASSIC: Role = Role {
    fill: rgb(0xd0d1d4),
    hovered: rgb(0xb1b2b5),
    pressed: rgb(0xb1b2b5),
    text: TEXT_DARK,
    shadow: rgb(0x58585a),
    border: BORDER,
    specular: [white(153), white(102)],
    specular_hovered: [white(204), white(153)],
};
const DISABLED_CLASSIC: Role = Role {
    fill: rgb(0xb1b2b5),
    hovered: rgb(0xb1b2b5),
    pressed: rgb(0xb1b2b5),
    text: rgb(0x58585a),
    shadow: rgb(0x8c8d90),
    border: rgb(0x58585a),
    specular: [black(0), black(0)],
    specular_hovered: [black(0), black(0)],
};
const MENU_ITEM_CLASSIC: Role = Role {
    fill: rgb(0x58585a),
    hovered: rgb(0x48494a),
    pressed: rgb(0x313233),
    text: TEXT,
    shadow: rgb(0x313233),
    border: rgb(0x8c8d90),
    specular: [black(0), black(0)],
    specular_hovered: [black(0), black(0)],
};
const BORDER_CLASSIC: Rgba = rgb(0x1e1e1f);
const NEUTRAL90_CLASSIC: Rgba = rgb(0x242425);
const NEUTRAL100_CLASSIC: Rgba = rgb(0x1e1e1f);
const HEADER_STRIP_CLASSIC: Rgba = rgb(0xb1b2b5);
const FIELD_CARET_CLASSIC: Rgba = rgb(0x6cc349);
const SUCCESS_TINT_CLASSIC: Rgba = rgb(0xa0e081);

/// The classic role for a current one, matched by its resting fill.
pub(super) fn role(role: Role) -> Role {
    match role.fill {
        fill if fill == NEUTRAL.fill => NEUTRAL_CLASSIC,
        fill if fill == NEUTRAL20.fill => NEUTRAL20_CLASSIC,
        fill if fill == NEUTRAL80.fill => NEUTRAL80_CLASSIC,
        fill if fill == PRIMARY_ROLE.fill => PRIMARY_ROLE_CLASSIC,
        fill if fill == SECONDARY.fill => SECONDARY_CLASSIC,
        fill if fill == DISABLED.fill => DISABLED_CLASSIC,
        fill if fill == MENU_ITEM.fill => MENU_ITEM_CLASSIC,
        _ => role,
    }
}

/// Every current solid colour beside the one it replaced.
pub(super) const SOLIDS: &[(Rgba, Rgba)] = &[
    (BORDER, BORDER_CLASSIC),
    (NEUTRAL90, NEUTRAL90_CLASSIC),
    (NEUTRAL100, NEUTRAL100_CLASSIC),
    (HEADER_STRIP, HEADER_STRIP_CLASSIC),
    (FIELD_CARET, FIELD_CARET_CLASSIC),
    (SUCCESS_TINT, SUCCESS_TINT_CLASSIC),
    (NEUTRAL.fill, NEUTRAL_CLASSIC.fill),
    (NEUTRAL.hovered, NEUTRAL_CLASSIC.hovered),
    (NEUTRAL.pressed, NEUTRAL_CLASSIC.pressed),
    (NEUTRAL.shadow, NEUTRAL_CLASSIC.shadow),
    (NEUTRAL20.fill, NEUTRAL20_CLASSIC.fill),
    (NEUTRAL20.hovered, NEUTRAL20_CLASSIC.hovered),
    (NEUTRAL20.pressed, NEUTRAL20_CLASSIC.pressed),
    (NEUTRAL20.shadow, NEUTRAL20_CLASSIC.shadow),
    (NEUTRAL80.fill, NEUTRAL80_CLASSIC.fill),
    (NEUTRAL80.hovered, NEUTRAL80_CLASSIC.hovered),
    (NEUTRAL80.pressed, NEUTRAL80_CLASSIC.pressed),
    (NEUTRAL80.shadow, NEUTRAL80_CLASSIC.shadow),
    (PRIMARY_ROLE.fill, PRIMARY_ROLE_CLASSIC.fill),
    (PRIMARY_ROLE.hovered, PRIMARY_ROLE_CLASSIC.hovered),
    (PRIMARY_ROLE.pressed, PRIMARY_ROLE_CLASSIC.pressed),
    (PRIMARY_ROLE.shadow, PRIMARY_ROLE_CLASSIC.shadow),
    (SECONDARY.fill, SECONDARY_CLASSIC.fill),
    (SECONDARY.hovered, SECONDARY_CLASSIC.hovered),
    (SECONDARY.pressed, SECONDARY_CLASSIC.pressed),
    (SECONDARY.shadow, SECONDARY_CLASSIC.shadow),
    (DISABLED.fill, DISABLED_CLASSIC.fill),
    (DISABLED.hovered, DISABLED_CLASSIC.hovered),
    (DISABLED.pressed, DISABLED_CLASSIC.pressed),
    (DISABLED.shadow, DISABLED_CLASSIC.shadow),
    (MENU_ITEM.fill, MENU_ITEM_CLASSIC.fill),
    (MENU_ITEM.hovered, MENU_ITEM_CLASSIC.hovered),
    (MENU_ITEM.pressed, MENU_ITEM_CLASSIC.pressed),
    (MENU_ITEM.shadow, MENU_ITEM_CLASSIC.shadow),
];

/// The classic colour for a current one, keeping its opacity.
pub(super) fn solid(color: Rgba) -> Rgba {
    let opaque = [color[0], color[1], color[2], 255];
    SOLIDS
        .iter()
        .find(|(current, _)| *current == opaque)
        .map_or(color, |(_, [r, g, b, _])| [*r, *g, *b, color[3]])
}
