//! Bedrock/Flarial-compatible launch flags and `minecraft://` / `rustbedrock://` URIs.

use std::path::PathBuf;

pub const DEFAULT_PORT: u16 = 19132;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaunchArgs {
    pub server: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub profile: Option<String>,
    pub minecraft_dir: Option<PathBuf>,
    /// A `.mcworld`, `.mcpack`, `.mcreplay`... passed by a file association.
    pub open_file: Option<PathBuf>,
    /// Extra server to append to `external_servers.txt` as `(name, host, port)`.
    pub add_server: Option<(String, String, u16)>,
    pub help: bool,
}

pub const USAGE: &str = "RustBedrock
  --server <host>          connect to a server after sign-in
  --port <port>            server port (default 19132)
  --username <name>        display name for LAN / offline worlds
  --profile <name>         client profile to load from profiles/
  --minecraft-dir <path>   use another com.mojang directory
  minecraft://connect?serverUrl=<host>&serverPort=<port>
  <file>                   open a .mcworld/.mcpack/.mcreplay/.rbprofile/.litematic file";

impl LaunchArgs {
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Self, String> {
        let mut out = Self::default();
        let mut it = args.into_iter();
        while let Some(arg) = it.next() {
            let (key, inline) = match arg.split_once('=') {
                Some((k, v)) if k.starts_with("--") => (k.to_string(), Some(v.to_string())),
                _ => (arg.clone(), None),
            };
            let mut value = || inline.clone().or_else(|| it.next()).ok_or(format!("{key} needs a value"));
            match key.as_str() {
                "--server" => out.server = Some(value()?),
                "--port" => out.port = Some(value()?.parse().map_err(|_| "--port must be 1-65535".to_string())?),
                "--username" => out.username = Some(value()?),
                "--profile" => out.profile = Some(value()?),
                "--minecraft-dir" => out.minecraft_dir = Some(value()?.into()),
                "--help" | "-h" => out.help = true,
                _ if arg.contains("://") => out.apply_uri(&arg)?,
                _ if arg.starts_with("--") => return Err(format!("unknown flag {arg}")),
                _ => out.open_file = Some(arg.into()),
            }
        }
        Ok(out)
    }

    /// Handles `minecraft://connect?serverUrl=..&serverPort=..`,
    /// `minecraft://?addExternalServer=Name|host:port` and the same under `rustbedrock://`.
    pub fn apply_uri(&mut self, uri: &str) -> Result<(), String> {
        let (scheme, rest) = uri.split_once("://").ok_or("not a URI")?;
        if !scheme.eq_ignore_ascii_case("minecraft") && !scheme.eq_ignore_ascii_case("rustbedrock") {
            return Err(format!("unsupported scheme {scheme}://"));
        }
        let query = rest.split_once('?').map_or("", |(_, q)| q);
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let v = percent_decode(v);
            match k.to_ascii_lowercase().as_str() {
                "serverurl" | "server" => self.server = Some(v),
                "serverport" | "port" => self.port = v.parse().ok(),
                "username" => self.username = Some(v),
                "profile" => self.profile = Some(v),
                "addexternalserver" => {
                    let (name, addr) = v.split_once('|').ok_or("addExternalServer needs Name|host:port")?;
                    let (host, port) = split_host_port(addr);
                    self.add_server = Some((name.to_string(), host, port));
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn target(&self) -> Option<(String, u16)> {
        let (host, port) = split_host_port(self.server.as_deref()?);
        Some((host, self.port.unwrap_or(port)))
    }
}

/// Splits `host:port`, `[v6]:port` or a bare host.
pub fn split_host_port(addr: &str) -> (String, u16) {
    if let Some(rest) = addr.strip_prefix('[')
        && let Some((host, tail)) = rest.split_once(']')
    {
        let port = tail.strip_prefix(':').and_then(|p| p.parse().ok());
        return (host.into(), port.unwrap_or(DEFAULT_PORT));
    }
    match addr.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => (host.into(), port.parse().unwrap_or(DEFAULT_PORT)),
        _ => (addr.into(), DEFAULT_PORT),
    }
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(if b[i] == b'+' { b' ' } else { b[i] });
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(a: &[&str]) -> LaunchArgs {
        LaunchArgs::parse(a.iter().map(|s| s.to_string())).unwrap()
    }

    #[test]
    fn flags_and_uris() {
        let a = parse(&["--server", "play.example.org", "--port=19133", "--username", "Ada", "--profile", "pvp"]);
        assert_eq!(a.target(), Some(("play.example.org".into(), 19133)));
        assert_eq!(a.username.as_deref(), Some("Ada"));
        let a = parse(&["minecraft://connect?serverUrl=a.b&serverPort=5"]);
        assert_eq!(a.target(), Some(("a.b".into(), 5)));
        let a = parse(&["minecraft://?addExternalServer=My%20Server|1.2.3.4:99"]);
        assert_eq!(a.add_server, Some(("My Server".into(), "1.2.3.4".into(), 99)));
        assert_eq!(split_host_port("[::1]:7"), ("::1".into(), 7));
        assert!(LaunchArgs::parse(["--bogus".to_string()]).is_err());
        assert!(LaunchArgs::parse(["https://x?server=a".to_string()]).is_err());
    }
}
