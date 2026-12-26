//! `minecraft:` links, as Bedrock and its launchers write them.

use bridge::contract::DEFAULT_BEDROCK_PORT as DEFAULT_PORT;

/// The URI scheme other launchers and web pages open Minecraft with.
const SCHEME: &str = "minecraft";

/// What opening a link asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchUri {
    /// `minecraft://connect?serverUrl=…&serverPort=…`: join this server.
    Connect(String),
    /// Any other link: just open the menu, as Bedrock does with links it does not know.
    Menu,
}

/// Whether `argument` is a Minecraft link rather than an option or a file.
pub fn is_launch_uri(argument: &str) -> bool {
    argument
        .split_once(':')
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case(SCHEME))
}

/// Reads a link. A connect link that names no usable server opens the menu, since any web page
/// can write one.
pub fn parse(argument: &str) -> LaunchUri {
    let Ok(uri) = url::Url::parse(argument) else {
        return LaunchUri::Menu;
    };
    // `minecraft://connect?…` puts the action in the host, `minecraft:connect?…` in the path.
    let action = uri
        .host_str()
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| uri.path())
        .trim_matches('/');
    if !action.eq_ignore_ascii_case("connect") {
        return LaunchUri::Menu;
    }
    let value = |name: &str| {
        uri.query_pairs()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.into_owned())
    };
    let port = match value("serverPort").map(|port| port.parse::<u16>()) {
        None => None,
        Some(Ok(port)) if port != 0 => Some(port),
        Some(_) => return LaunchUri::Menu,
    };
    value("serverUrl")
        .and_then(|host| server_address(&host, port))
        .map_or(LaunchUri::Menu, LaunchUri::Connect)
}

/// `host:port` for a server name. A port inside `host` counts when `port` is `None`; `None` when
/// the host cannot be a host name or IP address.
pub fn server_address(host: &str, port: Option<u16>) -> Option<String> {
    let host = host.trim();
    let (name, inline) = if let Some(rest) = host.strip_prefix('[') {
        let (address, tail) = rest.split_once(']')?;
        let inline = if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':')?.parse().ok()?)
        };
        (address, inline)
    } else {
        match host.split_once(':') {
            // More than one colon is a bare IPv6 address.
            Some((_, rest)) if rest.contains(':') => (host, None),
            Some((name, inline)) => (name, Some(inline.parse().ok()?)),
            None => (host, None),
        }
    };
    let port = port.or(inline).unwrap_or(DEFAULT_PORT);
    if port == 0 {
        return None;
    }
    if name.parse::<std::net::Ipv6Addr>().is_ok() {
        return Some(format!("[{name}]:{port}"));
    }
    let valid = !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'));
    valid.then(|| format!("{name}:{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connect(address: &str) -> LaunchUri {
        LaunchUri::Connect(address.to_owned())
    }

    #[test]
    fn connect_links_name_a_server() {
        for (link, expected) in [
            (
                "minecraft://connect?serverUrl=play.example.net&serverPort=19133",
                connect("play.example.net:19133"),
            ),
            (
                "minecraft://connect/?serverUrl=play.example.net",
                connect("play.example.net:19132"),
            ),
            (
                "minecraft:connect?serverurl=10.0.0.2",
                connect("10.0.0.2:19132"),
            ),
            (
                "MINECRAFT://connect?serverUrl=%3A%3A1&serverPort=1",
                connect("[::1]:1"),
            ),
        ] {
            assert!(is_launch_uri(link), "{link}");
            assert_eq!(parse(link), expected, "{link}");
        }
    }

    #[test]
    fn other_and_malformed_links_open_the_menu() {
        for link in [
            "minecraft:",
            "minecraft://",
            "minecraft://connect",
            "minecraft://connect?serverUrl=",
            "minecraft://connect?serverUrl=--socket-dir",
            "minecraft://connect?serverUrl=a%20b",
            "minecraft://connect?serverUrl=a&serverPort=70000",
            "minecraft://connect?serverUrl=a&serverPort=0",
            "minecraft:?addExternalServer=Name|play.example.net:19132",
            "minecraft://acceptRealmInvite?inviteID=x",
        ] {
            assert_eq!(parse(link), LaunchUri::Menu, "{link}");
        }
        assert!(!is_launch_uri("C:\\packs\\a.mcpack"));
        assert!(!is_launch_uri("--address"));
    }

    #[test]
    fn server_addresses_take_a_port_from_either_place() {
        for (host, port, expected) in [
            ("a.example", None, Some("a.example:19132")),
            ("a.example:5", None, Some("a.example:5")),
            ("a.example:5", Some(6), Some("a.example:6")),
            ("fe80::1", Some(7), Some("[fe80::1]:7")),
            ("[fe80::1]:8", None, Some("[fe80::1]:8")),
            ("a.example:x", None, None),
            ("a.example", Some(0), None),
            ("", None, None),
        ] {
            assert_eq!(
                server_address(host, port).as_deref(),
                expected,
                "{host} {port:?}"
            );
        }
    }
}
