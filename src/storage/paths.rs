//! Resolves the `com.mojang` directory of the official game and every sub-directory we share.

use std::path::{Path, PathBuf};

/// Directories created under `com.mojang/` on first launch.
pub const SUBDIRS: &[&str] = &[
    "minecraftWorlds",
    "resource_packs",
    "java_resource_packs",
    "behavior_packs",
    "shaderpacks",
    "schematics",
    "replays",
    "videos",
    "screenshots",
    "skins",
    "capes",
    "mods",
    "profiles",
    "exports",
    "vanilla_cache",
    "lod_cache",
    "minecraftpe",
];

/// Where the data root came from; shown in the launcher so users know what they are sharing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootKind {
    Override,
    Official,
    LegacyShared,
    AppPrivate,
    Local,
}

#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    pub kind: RootKind,
    /// Existing Flarial directories (configs, packs, profiles).
    pub flarial: Vec<PathBuf>,
}

fn writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".rb_probe_{}", std::process::id()));
    let ok = std::fs::write(&probe, b"ok").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

/// `(path, kind)` candidates in priority order.
fn candidates() -> Vec<(PathBuf, RootKind)> {
    let mut out = Vec::new();
    #[cfg(target_os = "android")]
    {
        // Scoped storage usually denies the first two on Android 11+; the probe below decides.
        out.push((
            "/storage/emulated/0/Android/data/com.mojang.minecraftpe/files/games/com.mojang".into(),
            RootKind::Official,
        ));
        out.push(("/storage/emulated/0/games/com.mojang".into(), RootKind::LegacyShared));
        if let Some(dir) = crate::platform::app_storage_dir() {
            out.push((dir.join("games/com.mojang"), RootKind::AppPrivate));
        }
    }
    #[cfg(target_os = "windows")]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let package = PathBuf::from(local).join("Packages").join("Microsoft.MinecraftUWP_8wekyb3d8bbwe");
        // Only share the UWP directory when the game is actually installed.
        if package.is_dir() {
            out.push((package.join("LocalState/games/com.mojang"), RootKind::Official));
        }
    }
    out.push(("games/com.mojang".into(), RootKind::Local));
    out
}

fn flarial_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "windows")]
    for var in ["LOCALAPPDATA", "APPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            dirs.push(PathBuf::from(base).join("Flarial"));
        }
    }
    #[cfg(target_os = "android")]
    {
        dirs.push("/storage/emulated/0/Flarial".into());
        dirs.push("/storage/emulated/0/Android/data/flarial.launcher/files/Flarial".into());
        dirs.push("/storage/emulated/0/Android/data/com.mojang.minecraftpe/files/Flarial".into());
    }
    dirs.retain(|d| d.is_dir());
    dirs
}

impl Paths {
    /// Picks the first writable candidate; `override_dir` (`--minecraft-dir`) always wins.
    pub fn resolve(override_dir: Option<&Path>) -> anyhow::Result<Self> {
        let mut list = Vec::new();
        if let Some(dir) = override_dir {
            list.push((dir.to_path_buf(), RootKind::Override));
        }
        list.extend(candidates());
        for (root, kind) in list {
            if writable(&root) {
                let paths = Self { root, kind, flarial: flarial_dirs() };
                paths.create_layout()?;
                return Ok(paths);
            }
            log::warn!("data directory {} is not writable, trying the next one", root.display());
            if kind == RootKind::Override {
                anyhow::bail!("--minecraft-dir {} is not writable", root.display());
            }
        }
        anyhow::bail!("no writable com.mojang directory found")
    }

    fn create_layout(&self) -> std::io::Result<()> {
        for dir in SUBDIRS {
            std::fs::create_dir_all(self.root.join(dir))?;
        }
        let servers = self.external_servers();
        if !servers.exists() {
            std::fs::write(servers, "")?;
        }
        Ok(())
    }

    pub fn dir(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
    pub fn worlds(&self) -> PathBuf {
        self.dir("minecraftWorlds")
    }
    pub fn options(&self) -> PathBuf {
        self.dir("minecraftpe/options.txt")
    }
    pub fn global_packs(&self) -> PathBuf {
        self.dir("minecraftpe/global_resource_packs.json")
    }
    pub fn external_servers(&self) -> PathBuf {
        self.dir("minecraftpe/external_servers.txt")
    }
    pub fn auth_cache(&self) -> PathBuf {
        self.dir("minecraftpe/auth_cache.json")
    }
    pub fn client_config(&self) -> PathBuf {
        self.dir("minecraftpe/rustbedrock.json")
    }

    /// Our own directory plus matching Flarial ones, e.g. `packs("resource_packs")`.
    pub fn shared_dirs(&self, name: &str) -> Vec<PathBuf> {
        let mut dirs = vec![self.dir(name)];
        for base in &self.flarial {
            for sub in [name, "Packs", "packs"] {
                let dir = base.join(sub);
                if dir.is_dir() && !dirs.contains(&dir) {
                    dirs.push(dir);
                }
            }
        }
        dirs
    }
}

/// Writes through a temporary file so a crash never leaves a half-written config or save.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// Joins an archive entry onto `base`, refusing absolute paths and `..` escapes.
pub fn safe_join(base: &Path, entry: &str) -> Option<PathBuf> {
    let mut out = base.to_path_buf();
    for part in entry.replace('\\', "/").split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            p if p.contains(':') || p.contains('\0') => return None,
            p => out.push(p),
        }
    }
    (out != base).then_some(out)
}

/// Makes user text safe to use as a file name.
pub fn sanitize(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.()".contains(c) { c } else { '_' })
        .collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() { "unnamed".into() } else { s }
}

/// `YYYY-MM-DD_HH-MM-SS` in UTC, used in generated file names.
pub fn timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d) = civil(secs.div_euclid(86400));
    let t = secs.rem_euclid(86400);
    format!("{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}", t / 3600, t / 60 % 60, t % 60)
}

/// Days since the Unix epoch to a proleptic Gregorian date.
pub fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::resolve(Some(dir.path())).unwrap();
        for sub in SUBDIRS {
            assert!(p.dir(sub).is_dir(), "{sub}");
        }
        assert!(p.external_servers().is_file());
    }

    #[test]
    fn archive_paths_cannot_escape() {
        let base = Path::new("/base");
        assert_eq!(safe_join(base, "a/b.txt"), Some("/base/a/b.txt".into()));
        assert_eq!(safe_join(base, "../x"), None);
        assert_eq!(safe_join(base, "a\\..\\..\\x"), None);
        assert_eq!(safe_join(base, "C:/x"), None);
        assert_eq!(safe_join(base, "/etc/x"), Some("/base/etc/x".into()));
    }

    #[test]
    fn dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_812), (2026, 12, 25));
    }
}
