//! Shared OreUI colours, control styles, type sizes and spacing. Sizes are in rem.

mod font;
pub use font::OreUiFont;

mod appearance;
mod classic;
mod metrics;
pub use appearance::Appearance;
pub use metrics::{
    BUTTON_DEPTH, BUTTON_HEIGHT, CANCEL_WIDTH, GUI_PIXELS_PER_REM, LOADING_FOOTER_AREA,
    LOADING_PAD, LOADING_PROGRESS_AREA, LOADING_WIDTH, PROGRESS_HEIGHT,
};

pub type Rgba = [u8; 4];

const fn rgb(value: u32) -> Rgba {
    [(value >> 16) as u8, (value >> 8) as u8, value as u8, 255]
}

const fn white(alpha: u8) -> Rgba {
    [255, 255, 255, alpha]
}

const fn black(alpha: u8) -> Rgba {
    [0, 0, 0, alpha]
}

pub const TEXT: Rgba = rgb(0xffffff);
pub const TEXT_DIMMER: Rgba = rgb(0xd0d1d4);
pub const TEXT_DIMMEST: Rgba = rgb(0xb1b2b5);
pub const TEXT_DARK: Rgba = rgb(0x1e1e1f);
pub const BORDER: Rgba = rgb(0x2c3f4d);
pub const OUTLINE: Rgba = rgb(0xffffff);
pub const OVERLAY_SCREEN: Rgba = black(128);
/// The dimming behind a modal.
pub const OVERLAY_MODAL: Rgba = black(179);
pub const TEXT_SHADOW: Rgba = black(77);

/// One semantic role's fills, text and edge colours.
#[derive(Clone, Copy)]
pub struct Role {
    pub fill: Rgba,
    pub hovered: Rgba,
    pub pressed: Rgba,
    pub text: Rgba,
    /// The elevated strip under a raised control.
    pub shadow: Rgba,
    /// The one-texel outline of a raised control.
    pub border: Rgba,
    /// Top-left and bottom-right inner edges.
    pub specular: [Rgba; 2],
    pub specular_hovered: [Rgba; 2],
}

pub const NEUTRAL: Role = Role {
    fill: rgb(0x1c2530),
    hovered: rgb(0x273444),
    pressed: rgb(0x141b24),
    text: TEXT,
    shadow: rgb(0x0f151c),
    border: BORDER,
    specular: [white(51), white(26)],
    specular_hovered: [white(51), white(26)],
};

pub const NEUTRAL20: Role = Role {
    fill: rgb(0x0f151d),
    hovered: rgb(0x1b2631),
    pressed: rgb(0x0b1016),
    text: TEXT,
    shadow: rgb(0x070a0e),
    border: BORDER,
    specular: [white(26), black(77)],
    specular_hovered: [white(26), black(77)],
};

pub const NEUTRAL80: Role = Role {
    fill: rgb(0x111821),
    hovered: rgb(0x1a2430),
    pressed: rgb(0x0d1219),
    text: TEXT,
    shadow: rgb(0x080c11),
    border: BORDER,
    specular: [white(26), black(102)],
    specular_hovered: [white(26), black(102)],
};

pub const PRIMARY_ROLE: Role = Role {
    fill: rgb(0x4de4ff),
    hovered: rgb(0x8aedff),
    pressed: rgb(0x2fc3de),
    text: rgb(0x06202a),
    shadow: rgb(0x23a5c2),
    border: BORDER,
    specular: [white(51), white(26)],
    specular_hovered: [white(102), white(77)],
};

pub const SECONDARY: Role = Role {
    fill: rgb(0x222d3a),
    hovered: rgb(0x2e3d4f),
    pressed: rgb(0x1a232e),
    text: TEXT,
    shadow: rgb(0x131b24),
    border: BORDER,
    specular: [white(38), white(20)],
    specular_hovered: [white(64), white(38)],
};

pub const DESTRUCTIVE: Role = Role {
    fill: rgb(0xca3636),
    hovered: rgb(0xc02d2d),
    pressed: rgb(0xad1d1d),
    text: TEXT,
    shadow: rgb(0xad1d1d),
    border: BORDER,
    specular: [white(51), white(26)],
    specular_hovered: [white(128), white(102)],
};

/// A disabled raised control in every role: no speculars.
pub const DISABLED: Role = Role {
    fill: rgb(0x2a323c),
    hovered: rgb(0x2a323c),
    pressed: rgb(0x2a323c),
    text: rgb(0x7b8896),
    shadow: rgb(0x222932),
    border: rgb(0x2c3f4d),
    specular: [black(0), black(0)],
    specular_hovered: [black(0), black(0)],
};

/// Which kind of screen is drawing: menus, or gameplay screens (death, bed).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Bundle {
    #[default]
    Menus,
    Gameplay,
}

/// Menu screens draw the same flat faces as gameplay screens.
pub const MENU_NEUTRAL: Role = NEUTRAL;
pub const MENU_SECONDARY: Role = SECONDARY;
pub const MENU_DESTRUCTIVE: Role = DESTRUCTIVE;

/// Classic menus and the startup window edge a pressed or focused button with these.
pub const MENU_SPECULAR_ACTIVE: [Rgba; 2] = [white(51), white(26)];

/// The modal menu item surface (`neutral60`): fills per state and its borders.
pub const MENU_ITEM: Role = Role {
    fill: rgb(0x1f2935),
    hovered: rgb(0x2a3848),
    pressed: rgb(0x171f29),
    text: TEXT,
    shadow: rgb(0x171f29),
    border: rgb(0x2c3f4d),
    specular: [black(0), black(0)],
    specular_hovered: [black(0), black(0)],
};
pub const MENU_ITEM_DISABLED: Role = Role {
    fill: rgb(0x48494a),
    hovered: rgb(0x48494a),
    pressed: rgb(0x48494a),
    text: TEXT_DIMMEST,
    border: rgb(0x8c8d90),
    ..MENU_ITEM
};

/// Text field facts from `baseTextField*`: white text, dimmest placeholder, green caret.
pub const FIELD_PLACEHOLDER: Rgba = rgb(0xb1b2b5);
pub const FIELD_CARET: Rgba = rgb(0x4de3fe);

/// Section tints: informative and destructive follow the vanilla theme; success, which also marks
/// the selected category, is the accent.
pub const INFORMATIVE_TINT: Rgba = rgb(0x8cb3ff);
pub const SUCCESS_TINT: Rgba = rgb(0x4ee5ff);
pub const DESTRUCTIVE_TINT: Rgba = rgb(0xff8080);

/// Solid surfaces.
pub const NEUTRAL90: Rgba = rgb(0x0d131a);
pub const NEUTRAL100: Rgba = rgb(0x090d12);
pub const HEADER_STRIP: Rgba = rgb(0x2c404f);
/// The neutral bevel: a light top edge over a dark bottom one.
pub const BEVEL_LIGHT: Rgba = white(26);
pub const BEVEL_DARK: Rgba = black(77);

/// A semantic face with its CSS em size and line height in rem.
#[derive(Clone, Copy)]
pub struct Type {
    pub size: f32,
    pub line: f32,
    pub face: OreUiFont,
}

pub const HEADER3: Type = Type {
    size: 3.2,
    line: 4.0,
    face: OreUiFont::Ten,
};
pub const HEADER5: Type = Type {
    size: 2.0,
    line: 2.4,
    face: OreUiFont::Ten,
};
pub const SECTION_HEADER: Type = Type {
    size: 1.6,
    line: 2.0,
    face: OreUiFont::Ten,
};
pub const BODY: Type = Type {
    size: 1.6,
    line: 2.0,
    face: OreUiFont::Seven,
};
pub const CAPTION: Type = Type {
    size: 1.4,
    line: 2.0,
    face: OreUiFont::Seven,
};
pub const PRIMARY_BUTTON: Type = Type {
    size: 2.0,
    line: 2.4,
    face: OreUiFont::Ten,
};
pub const SECONDARY_BUTTON: Type = Type {
    size: 1.6,
    line: 2.0,
    face: OreUiFont::Seven,
};

pub const LETTER_SPACING: f32 = 0.04;

/// Spacer steps 1..=8 in rem.
pub const SPACE: [f32; 8] = [0.4, 0.8, 1.2, 1.6, 2.0, 2.4, 3.2, 6.4];
/// The standard one-texel edge.
pub const EDGE: f32 = 0.2;
/// Corner radii of panels and of buttons.
pub const PANEL_RADIUS: f32 = 1.2;
pub const BUTTON_RADIUS: f32 = 0.8;
/// Header bar height including its bottom strip.
pub const HEADER_HEIGHT: f32 = 4.8;
