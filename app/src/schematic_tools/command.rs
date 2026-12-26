//! The `.schem` chat commands.

use schematics::LayerFilter;

/// What a chat line starts with to reach this client instead of the server.
const PREFIX: &str = ".schem";

pub(super) const HELP: [&str; 12] = [
    ".schem list: schematics you can load",
    ".schem load <name>: place one at your feet",
    ".schem move <x> <y> <z> | here: move it",
    ".schem rotate: turn it a quarter turn clockwise",
    ".schem layer all | single <y> | below <y> | above <y> | range <low> <high>",
    ".schem hide | show | unload",
    ".schem status: how the blocks near you compare",
    ".schem materials: the items it takes",
    ".schem pin | unpin: keep that list and what you carry on screen",
    ".schem easy on | off: hold the wanted block when you place one",
    ".schem pos1 | pos2 [<x> <y> <z>]: pick the corners of an area",
    ".schem save <name>: save the area as a .litematic",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Command {
    Help,
    List,
    Load(String),
    /// `None` is the player's own block, here and below.
    Move(Option<[i32; 3]>),
    Rotate,
    Layer(LayerFilter),
    Show(bool),
    Unload,
    Status,
    Materials,
    Pin(bool),
    EasyPlace(bool),
    Corner(usize, Option<[i32; 3]>),
    Save(String),
}

/// The text after the prefix, or `None` for ordinary chat.
pub(super) fn arguments(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix(PREFIX)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// Reads the text [`arguments`] returned; `None` when it is not a command.
pub(super) fn parse(arguments: &str) -> Option<Command> {
    let (name, rest) = arguments
        .split_once(char::is_whitespace)
        .map_or((arguments, ""), |(name, rest)| (name, rest.trim()));
    let text = || (!rest.is_empty()).then(|| rest.to_owned());
    Some(match name {
        "" | "help" => Command::Help,
        "list" => Command::List,
        "load" => Command::Load(text()?),
        "here" => Command::Move(None),
        "move" => Command::Move(Some(numbers(rest)?)),
        "rotate" => Command::Rotate,
        "layer" => Command::Layer(layer(rest)?),
        "show" => Command::Show(true),
        "hide" => Command::Show(false),
        "unload" => Command::Unload,
        "status" => Command::Status,
        "materials" => Command::Materials,
        "pin" => Command::Pin(true),
        "unpin" => Command::Pin(false),
        "easy" => Command::EasyPlace(match rest {
            "on" => true,
            "off" => false,
            _ => return None,
        }),
        "pos1" | "pos2" => Command::Corner(
            usize::from(name == "pos2"),
            if rest.is_empty() {
                None
            } else {
                Some(numbers(rest)?)
            },
        ),
        "save" => Command::Save(text()?),
        _ => return None,
    })
}

fn layer(text: &str) -> Option<LayerFilter> {
    let (kind, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let one = || numbers::<1>(rest).map(|[y]| y);
    Some(match kind {
        "all" if rest.is_empty() => LayerFilter::All,
        "single" => LayerFilter::Single(one()?),
        "below" => LayerFilter::Below(one()?),
        "above" => LayerFilter::Above(one()?),
        "range" => {
            let [a, b] = numbers(rest)?;
            LayerFilter::Range(a.min(b), a.max(b))
        }
        _ => return None,
    })
}

/// Exactly `N` whole numbers.
fn numbers<const N: usize>(text: &str) -> Option<[i32; N]> {
    text.split_whitespace()
        .map(|word| word.parse().ok())
        .collect::<Option<Vec<i32>>>()?
        .try_into()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_prefix_as_a_whole_word_is_taken_from_chat() {
        assert_eq!(arguments(" .schem  load My House "), Some("load My House"));
        assert_eq!(arguments(".schem"), Some(""));
        for chat in ["hello", ".schematic", "say .schem list", "/schem list"] {
            assert_eq!(arguments(chat), None, "{chat}");
        }
    }

    #[test]
    fn commands_read_their_arguments() {
        for (text, command) in [
            ("", Command::Help),
            ("load My House", Command::Load("My House".into())),
            ("here", Command::Move(None)),
            ("move 1 -2 3", Command::Move(Some([1, -2, 3]))),
            ("layer all", Command::Layer(LayerFilter::All)),
            ("layer range 9 4", Command::Layer(LayerFilter::Range(4, 9))),
            ("hide", Command::Show(false)),
            ("pin", Command::Pin(true)),
            ("easy off", Command::EasyPlace(false)),
            ("pos1", Command::Corner(0, None)),
            ("pos2 1 2 3", Command::Corner(1, Some([1, 2, 3]))),
            ("save base", Command::Save("base".into())),
        ] {
            assert_eq!(parse(text), Some(command), "{text}");
        }
        for text in [
            "load",
            "move 1 2",
            "move a b c",
            "layer",
            "layer single",
            "pos1 1",
            "easy",
            "x",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }
}
