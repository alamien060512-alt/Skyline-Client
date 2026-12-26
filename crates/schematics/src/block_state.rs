//! One Java block state and how a rotation about the vertical axis changes it.

use std::{collections::BTreeMap, fmt};

use crate::{Rotation, SchematicError};

/// A Java block id with its properties.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct BlockState {
    name: String,
    properties: BTreeMap<String, String>,
}

/// Properties that say which way a placed block points or which half or part of it a cell holds.
/// The others follow from neighbours, redstone or growth, so a mismatch is not a wrong placement.
const PLACED_PROPERTIES: [&str; 14] = [
    "attachment",
    "axis",
    "face",
    "facing",
    "half",
    "hinge",
    "layers",
    "orientation",
    "part",
    "rotation",
    "type",
    "candles",
    "eggs",
    "pickles",
];

const HORIZONTAL: [&str; 4] = ["north", "east", "south", "west"];

impl BlockState {
    /// A state from its id and properties; an id without a namespace is Minecraft's.
    pub fn new<K: Into<String>, V: Into<String>>(
        name: &str,
        properties: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Self {
            name: if name.contains(':') {
                name.to_owned()
            } else {
                format!("minecraft:{name}")
            },
            properties: properties
                .into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect(),
        }
    }

    #[must_use]
    pub fn air() -> Self {
        Self::new("minecraft:air", [("", ""); 0])
    }

    /// Parses block-state syntax: `minecraft:oak_log[axis=y]`.
    pub fn parse(text: &str) -> Result<Self, SchematicError> {
        let invalid = || SchematicError::BlockState(text.to_owned());
        let (name, properties) = match text.split_once('[') {
            Some((name, rest)) => (name, rest.strip_suffix(']').ok_or_else(invalid)?),
            None => (text, ""),
        };
        if name.is_empty() {
            return Err(invalid());
        }
        let properties = properties
            .split(',')
            .filter(|pair| !pair.is_empty())
            .map(|pair| pair.split_once('=').ok_or_else(invalid))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self::new(name, properties))
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn properties(&self) -> impl Iterator<Item = (&str, &str)> {
        self.properties
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    #[must_use]
    pub fn property(&self, key: &str) -> Option<&str> {
        self.properties.get(key).map(String::as_str)
    }

    #[must_use]
    pub fn is_air(&self) -> bool {
        matches!(
            self.name.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    }

    /// Whether `placed` points the way this state asks. A property either side lacks matches, since
    /// Bedrock has no counterpart for some Java properties.
    #[must_use]
    pub fn same_placement(&self, placed: &Self) -> bool {
        PLACED_PROPERTIES
            .iter()
            .all(|key| match (self.property(key), placed.property(key)) {
                (Some(wanted), Some(found)) => wanted == found,
                _ => true,
            })
    }

    /// The state after turning the block clockwise, seen from above.
    #[must_use]
    pub fn rotated(&self, rotation: Rotation) -> Self {
        let turns = rotation.quarter_turns();
        if turns == 0 {
            return self.clone();
        }
        let properties = self
            .properties
            .iter()
            .map(|(key, value)| {
                // Fences, panes, walls and redstone name a property after each side.
                let key = turn_direction(key, turns).unwrap_or(key.as_str());
                let value = match key {
                    "axis" if turns % 2 == 1 => match value.as_str() {
                        "x" => "z".to_owned(),
                        "z" => "x".to_owned(),
                        _ => value.clone(),
                    },
                    // Signs, banners and skulls turn in sixteenths.
                    "rotation" => value.parse::<u8>().map_or_else(
                        |_| value.clone(),
                        |step| ((step + 4 * turns) % 16).to_string(),
                    ),
                    // Jigsaws and crafters (`down_east`) and rails (`ascending_east`, `south_west`).
                    "orientation" | "shape" => turn_words(value, turns),
                    _ => turn_direction(value, turns).unwrap_or(value).to_owned(),
                };
                (key.to_owned(), value)
            })
            .collect();
        Self {
            name: self.name.clone(),
            properties,
        }
    }
}

/// The horizontal direction `turns` quarter turns clockwise of `direction`.
fn turn_direction(direction: &str, turns: u8) -> Option<&'static str> {
    let index = HORIZONTAL.iter().position(|name| *name == direction)?;
    Some(HORIZONTAL[(index + usize::from(turns)) % 4])
}

/// Turns every direction in an underscore-separated value. Two horizontal directions go back to
/// the order Java names them in, north or south first.
fn turn_words(value: &str, turns: u8) -> String {
    let mut words: Vec<&str> = value
        .split('_')
        .map(|word| turn_direction(word, turns).unwrap_or(word))
        .collect();
    if let [first, second] = words[..] {
        let straight_or_corner = HORIZONTAL.contains(&first) && HORIZONTAL.contains(&second);
        let swapped = matches!(
            (first, second),
            ("south", "north") | ("west", "east") | ("east" | "west", "north" | "south")
        );
        if straight_or_corner && swapped {
            words.swap(0, 1);
        }
    }
    words.join("_")
}

impl fmt::Display for BlockState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)?;
        for (index, (key, value)) in self.properties.iter().enumerate() {
            f.write_str(if index == 0 { "[" } else { "," })?;
            write!(f, "{key}={value}")?;
        }
        if !self.properties.is_empty() {
            f.write_str("]")?;
        }
        Ok(())
    }
}
