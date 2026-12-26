//! Text the widgets show.

/// Minutes and seconds, with hours once there are any.
pub fn duration(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// An effect's remaining time; an infinite one has none.
pub fn effect_time(ticks: Option<u64>) -> String {
    ticks.map_or_else(|| "\u{221e}".into(), |ticks| duration(ticks / 20))
}

/// An effect level above one, from its zero-based amplifier, with a leading space.
pub fn level(amplifier: i32) -> String {
    const NUMERALS: [&str; 10] = ["", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];
    match usize::try_from(amplifier) {
        Ok(0) | Err(_) => String::new(),
        Ok(index) => NUMERALS
            .get(index)
            .map_or_else(|| format!(" {}", index + 1), |name| format!(" {name}")),
    }
}

/// An effect's name from its icon path, such as `textures/ui/jump_boost_effect`.
pub fn effect_name(texture: &str) -> String {
    let file = texture.rsplit('/').next().unwrap_or(texture);
    title(file.strip_suffix("_effect").unwrap_or(file))
}

/// A biome's name from its identifier, such as `minecraft:birch_forest`.
pub fn biome(identifier: &str) -> String {
    title(identifier.rsplit(':').next().unwrap_or(identifier))
}

/// Memory in use, as a share of what the device has when `percent`.
pub fn memory(used: u64, total: u64, percent: bool) -> String {
    const GIB: f64 = (1_u64 << 30) as f64;
    if percent {
        format!("{:.0}% RAM", used as f64 * 100.0 / total.max(1) as f64)
    } else {
        format!("{:.1} / {:.1} GB", used as f64 / GIB, total as f64 / GIB)
    }
}

/// Snake case as separate capitalised words.
fn title(name: &str) -> String {
    name.split('_')
        .filter_map(|word| {
            let mut letters = word.chars();
            let first = letters.next()?.to_uppercase();
            Some(first.chain(letters).collect::<String>())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A short caption for a physical key.
pub fn key(name: &str) -> String {
    match name {
        "MouseLeft" => "LMB".into(),
        "MouseRight" => "RMB".into(),
        "MouseMiddle" => "MMB".into(),
        "Space" => "Space".into(),
        "ShiftLeft" | "ShiftRight" => "Shift".into(),
        "ControlLeft" | "ControlRight" => "Ctrl".into(),
        "AltLeft" | "AltRight" => "Alt".into(),
        "ArrowUp" => "Up".into(),
        "ArrowDown" => "Down".into(),
        "ArrowLeft" => "Left".into(),
        "ArrowRight" => "Right".into(),
        _ => ["Key", "Digit"]
            .into_iter()
            .find_map(|prefix| name.strip_prefix(prefix))
            .unwrap_or(name)
            .chars()
            .take(5)
            .collect(),
    }
}

/// The local time of day.
pub fn clock(unix_ms: u64, offset_seconds: i32, day: bool, seconds: bool) -> String {
    let local = (unix_ms / 1000) as i64 + i64::from(offset_seconds);
    let of_day = local.rem_euclid(86_400);
    let (hour, minute, second) = (of_day / 3600, of_day / 60 % 60, of_day % 60);
    let shown = if day { hour } else { (hour + 11) % 12 + 1 };
    let mut text = if day {
        format!("{shown:02}:{minute:02}")
    } else {
        format!("{shown}:{minute:02}")
    };
    if seconds {
        text.push_str(&format!(":{second:02}"));
    }
    if !day {
        text.push_str(if hour < 12 { " AM" } else { " PM" });
    }
    text
}

/// The compass point and axis an actor yaw (degrees, left positive, 0 facing north) faces.
pub fn facing(yaw: f32) -> &'static str {
    const POINTS: [&str; 8] = [
        "N -Z", "NW -X-Z", "W -X", "SW -X+Z", "S +Z", "SE +X+Z", "E +X", "NE +X-Z",
    ];
    POINTS[(yaw.rem_euclid(360.0) / 45.0).round() as usize % 8]
}

/// The block an axis position lies in.
pub fn block(position: f32) -> i32 {
    position.floor() as i32
}

/// What a destination identity shows as: an address without the default port, or a local world.
pub fn server(identity: &str) -> &str {
    if identity.starts_with("local:") {
        "Local world"
    } else {
        identity.strip_suffix(":19132").unwrap_or(identity)
    }
}

/// Durability left, by the armor widget's style option.
pub fn durability(damage: u32, max: u32, style: usize) -> String {
    let left = max.saturating_sub(damage);
    match style {
        1 => format!(
            "{}%",
            (u64::from(left) * 100).div_ceil(u64::from(max.max(1)))
        ),
        2 => format!("{left}/{max}"),
        _ => left.to_string(),
    }
}

/// Green at full durability, through yellow, to red.
pub fn durability_color(damage: u32, max: u32) -> [f32; 3] {
    let left = 1.0 - (damage as f32 / max.max(1) as f32).clamp(0.0, 1.0);
    [(2.0 - 2.0 * left).min(1.0), (2.0 * left).min(1.0), 0.25]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biomes_and_memory_read_naturally() {
        assert_eq!(biome("minecraft:birch_forest"), "Birch Forest");
        assert_eq!(biome("plains"), "Plains");
        let gib = 1 << 30;
        assert_eq!(memory(3 * gib / 2, 16 * gib, false), "1.5 / 16.0 GB");
        assert_eq!(memory(4 * gib, 16 * gib, true), "25% RAM");
        assert_eq!(memory(1, 0, true), "100% RAM");
    }

    #[test]
    fn times_and_levels_read_naturally() {
        assert_eq!(duration(59), "0:59");
        assert_eq!(duration(3_725), "1:02:05");
        assert_eq!(effect_time(Some(1_799)), "1:29");
        assert_eq!(effect_time(None), "\u{221e}");
        assert_eq!(
            [level(0), level(1), level(11), level(-1)],
            ["", " II", " 12", ""]
        );
        let evening = (18 * 3600 + 5 * 60 + 9) * 1000;
        assert_eq!(clock(evening, 0, true, false), "18:05");
        assert_eq!(clock(evening, 3600, false, true), "7:05:09 PM");
        assert_eq!(clock(0, 0, false, false), "12:00 AM");
        assert_eq!(clock(0, -3600, true, false), "23:00");
    }

    #[test]
    fn effects_and_keys_have_short_names() {
        assert_eq!(effect_name("textures/ui/jump_boost_effect"), "Jump Boost");
        assert_eq!(effect_name(""), "");
        assert_eq!(key("KeyW"), "W");
        assert_eq!(key("Digit4"), "4");
        assert_eq!(key("MouseLeft"), "LMB");
        assert_eq!(key("BracketLeft"), "Brack");
    }

    #[test]
    fn facing_follows_actor_yaw() {
        assert_eq!(facing(0.0), "N -Z");
        assert_eq!(facing(90.0), "W -X");
        assert_eq!(facing(-90.0), "E +X");
        assert_eq!(facing(180.0), "S +Z");
        assert_eq!(facing(359.0), "N -Z");
        assert_eq!(facing(22.6), "NW -X-Z");
    }

    #[test]
    fn durability_follows_its_style_and_color() {
        assert_eq!(durability(63, 363, 0), "300");
        assert_eq!(durability(362, 363, 1), "1%");
        assert_eq!(durability(0, 363, 2), "363/363");
        assert_eq!(durability(9, 0, 1), "0%");
        assert_eq!(durability_color(0, 100), [0.0, 1.0, 0.25]);
        assert_eq!(durability_color(100, 100), [1.0, 0.0, 0.25]);
    }

    #[test]
    fn servers_hide_only_the_default_port() {
        assert_eq!(server("play.example.net:19132"), "play.example.net");
        assert_eq!(server("play.example.net:19133"), "play.example.net:19133");
        assert_eq!(server("local:abc"), "Local world");
        assert_eq!(block(-0.5), -1);
    }
}
