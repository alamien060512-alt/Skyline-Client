//! Profile codes: one profile as a short line of text a player can copy to someone else.
//!
//! A code is `E1` and the unpadded base64url of one entry for each difference from the defaults:
//! a two-byte hash of the module and field ids, then its value. Codes therefore survive a
//! reordered catalogue.

use crate::config::{Profile, Value, world_key};
use crate::modules::{Kind, MODULES, Place};

const PREFIX: &str = "E1";
/// The longest text a panel field holds.
pub const MAX_CHARS: usize = 256;
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Field names of the entries that are not options; no option may use them.
const ENABLED: &str = "on";
const PINNED: &str = "pin";
const PLACED: &str = "at";

/// What a code left out to fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Export {
    Complete,
    WithoutPlaces,
}

/// The entry name of a module's field.
fn hash(module: &str, field: &str) -> u16 {
    let hash = world_key(&format!("{module}.{field}"));
    (hash >> 16) as u16 ^ hash as u16
}

/// Encodes `profile`, dropping widget places when they do not fit. None when it is still too
/// long. Keys are left out: they belong to a keyboard, not a profile.
pub fn export(profile: &Profile) -> Option<(String, Export)> {
    [Export::Complete, Export::WithoutPlaces]
        .into_iter()
        .map(|kind| (encode(profile, kind == Export::Complete), kind))
        .find(|(code, _)| code.len() <= MAX_CHARS)
}

fn encode(profile: &Profile, places: bool) -> String {
    let defaults = Profile::default();
    let mut bytes = Vec::new();
    for (index, module) in MODULES.iter().enumerate() {
        let (state, default) = (profile.state(index), defaults.state(index));
        let mut entry = |field: &str, data: &[u8]| {
            bytes.extend(hash(module.id, field).to_le_bytes());
            bytes.extend(data);
        };
        if state.enabled != default.enabled {
            entry(ENABLED, &[u8::from(state.enabled)]);
        }
        if state.pinned {
            entry(PINNED, &[1]);
        }
        if let Some(place) = state
            .place
            .filter(|_| places && state.place != default.place)
        {
            let [x, y] = place
                .offset
                .map(|value| (value.round() as i16).to_le_bytes());
            let anchor = place.anchor[0] * 3 + place.anchor[1];
            entry(PLACED, &[anchor, x[0], x[1], y[0], y[1]]);
        }
        for ((spec, value), default) in module
            .options
            .iter()
            .zip(&state.values)
            .zip(&default.values)
        {
            let step = match (value, spec.kind) {
                _ if value == default => continue,
                (Value::Bool(value), _) => u8::from(*value),
                (Value::Choice(value), _) => *value as u8,
                (Value::Number(value), Kind::Slider { min, step, .. }) => {
                    ((value - min) / step).round() as u8
                }
                _ => continue,
            };
            entry(spec.id, &[step]);
        }
    }
    format!("{PREFIX}{}", base64(&bytes))
}

/// Reads a code made by [`export`]. None when it is not one.
pub fn import(code: &str) -> Option<Profile> {
    let bytes = unbase64(code.trim().strip_prefix(PREFIX)?)?;
    let mut profile = Profile::default();
    let mut rest = bytes.as_slice();
    while let [low, high, value, tail @ ..] = rest {
        rest = tail;
        let name = u16::from_le_bytes([*low, *high]);
        let index = MODULES.iter().position(|module| {
            [ENABLED, PINNED, PLACED]
                .into_iter()
                .chain(module.options.iter().map(|spec| spec.id))
                .any(|field| hash(module.id, field) == name)
        })?;
        let module = &MODULES[index];
        let state = profile.state_mut(index);
        if name == hash(module.id, ENABLED) {
            state.enabled = *value == 1;
        } else if name == hash(module.id, PINNED) {
            state.pinned = *value == 1;
        } else if name == hash(module.id, PLACED) {
            let [x0, x1, y0, y1, tail @ ..] = rest else {
                return None;
            };
            rest = tail;
            if state.place.is_some() && *value < 9 {
                state.place = Some(Place {
                    anchor: [value / 3, value % 3],
                    offset: [[*x0, *x1], [*y0, *y1]]
                        .map(|bytes| f32::from(i16::from_le_bytes(bytes))),
                });
            }
        } else {
            let option = module
                .options
                .iter()
                .position(|spec| hash(module.id, spec.id) == name)?;
            state.values[option] = match module.options[option].kind {
                Kind::Toggle(_) => Value::Bool(*value == 1),
                Kind::Choice { names, .. } if usize::from(*value) < names.len() => {
                    Value::Choice(usize::from(*value))
                }
                Kind::Slider { min, max, step, .. } => {
                    Value::Number((min + f32::from(*value) * step).min(max))
                }
                _ => return None,
            };
        }
    }
    rest.is_empty().then_some(profile)
}

fn base64(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let word = chunk.iter().enumerate().fold(0u32, |word, (at, byte)| {
            word | u32::from(*byte) << (16 - 8 * at)
        });
        for at in 0..=chunk.len() {
            text.push(char::from(ALPHABET[(word >> (18 - 6 * at)) as usize & 63]));
        }
    }
    text
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() * 3 / 4);
    for chunk in text.as_bytes().chunks(4) {
        if chunk.len() == 1 {
            return None;
        }
        let mut word = 0u32;
        for (at, character) in chunk.iter().enumerate() {
            let value = ALPHABET.iter().position(|known| known == character)?;
            word |= (value as u32) << (18 - 6 * at);
        }
        bytes.extend(&word.to_be_bytes()[1..chunk.len()]);
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module;

    #[test]
    fn codes_round_trip_everything_but_keys() {
        let mut profile = Profile::default();
        profile.state_mut(module!("zoom")).enabled = true;
        profile.state_mut(module!("fps")).pinned = true;
        profile.state_mut(module!("fps")).place = Some(Place {
            anchor: [2, 1],
            offset: [-300.0, 12.0],
        });
        let (crosshair, style) = module!("crosshair", "style");
        profile.state_mut(crosshair).values[style] = Value::Choice(3);
        let (time, hour) = module!("time", "hour");
        profile.state_mut(time).values[hour] = Value::Number(23.75);
        let mut sent = profile.clone();
        let (zoom, key) = module!("zoom", "key");
        sent.state_mut(zoom).values[key] = Value::Key("KeyV".into());
        let (code, kind) = export(&sent).unwrap();
        assert_eq!(kind, Export::Complete);
        assert_eq!(import(&format!(" {code} ")), Some(profile));
    }

    #[test]
    fn long_profiles_drop_places_and_garbage_is_refused() {
        let mut profile = Profile::default();
        for index in 0..MODULES.len() {
            let state = profile.state_mut(index);
            state.place = state.place.map(|place| Place {
                offset: [1.0, 2.0],
                ..place
            });
            state.enabled = !state.enabled;
        }
        let (code, kind) = export(&profile).unwrap();
        assert_eq!(kind, Export::WithoutPlaces);
        assert!(import(&code).is_some());
        for garbage in ["", "hello", "E1*", "E1AAAAA", "E1AAAA"] {
            assert_eq!(import(garbage), None, "{garbage}");
        }
    }

    #[test]
    fn every_entry_name_is_unique_and_sliders_fit_a_byte() {
        let mut seen = std::collections::BTreeSet::new();
        for module in MODULES {
            for field in [ENABLED, PINNED, PLACED] {
                assert!(seen.insert(hash(module.id, field)), "{}.{field}", module.id);
            }
            for spec in module.options {
                assert!(
                    seen.insert(hash(module.id, spec.id)),
                    "{}.{}",
                    module.id,
                    spec.id
                );
                if let Kind::Slider { min, max, step, .. } = spec.kind {
                    assert!((max - min) / step <= 255.0, "{}.{}", module.id, spec.id);
                }
            }
        }
    }
}
