//! Windows integration, with portable fallbacks used for development builds.

use std::path::{Path, PathBuf};

/// Opens an `https://` page (or a local folder) with the default handler.
pub fn open_url(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        log::warn!("refused to open {url}");
        return;
    }
    open(url.as_ref());
}
pub fn open_folder(dir: &Path) {
    open(dir.as_os_str());
}

fn open(what: &std::ffi::OsStr) {
    #[cfg(windows)]
    let r = std::process::Command::new("explorer.exe").arg(what).spawn();
    #[cfg(not(windows))]
    let r = std::process::Command::new("xdg-open").arg(what).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
    if let Err(e) = r {
        log::warn!("could not open {}: {e}", what.display());
    }
}

/// Native multi-select picker. Blocks, so call it from a worker thread.
pub fn pick_files() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("Minecraft files", &["mcpack", "mcaddon", "mcworld", "zip", "litematic", "schem", "mcreplay", "wasm", "rbmod", "rbprofile", "png"])
        .pick_files()
        .unwrap_or_default()
}

/// URIs handed over while running; only Android delivers them this way.
pub fn take_opened() -> Vec<String> {
    vec![]
}

/// Registers `rustbedrock://` for the current user, and `minecraft://` only when nothing else
/// (normally the official game) already handles it.
#[cfg(windows)]
pub fn register_protocols() -> std::io::Result<()> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER};
    let exe = std::env::current_exe()?;
    let command = format!("\"{}\" \"%1\"", exe.display());
    let taken = RegKey::predef(HKEY_CLASSES_ROOT).open_subkey("minecraft").is_ok();
    for scheme in ["rustbedrock", "minecraft"] {
        let path = format!("Software\\Classes\\{scheme}");
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let ours = user
            .open_subkey(format!("{path}\\shell\\open\\command"))
            .and_then(|k| k.get_value::<String, _>(""))
            .is_ok_and(|c| c.to_lowercase().contains("rustbedrock"));
        if scheme == "minecraft" && taken && !ours {
            continue;
        }
        let (key, _) = user.create_subkey(&path)?;
        key.set_value("", &format!("URL:{scheme}"))?;
        key.set_value("URL Protocol", &"")?;
        key.create_subkey("DefaultIcon")?.0.set_value("", &format!("\"{}\",0", exe.display()))?;
        key.create_subkey("shell\\open\\command")?.0.set_value("", &command)?;
    }
    Ok(())
}
#[cfg(not(windows))]
pub fn register_protocols() -> std::io::Result<()> {
    Ok(())
}

/// Encrypts or decrypts with the Windows user's data-protection key.
#[cfg(windows)]
pub fn dpapi(data: &[u8], encrypt: bool) -> anyhow::Result<Vec<u8>> {
    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }
    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(input: *const Blob, description: *const u16, entropy: *const Blob, reserved: *const u8, prompt: *const u8, flags: u32, output: *mut Blob) -> i32;
        fn CryptUnprotectData(input: *const Blob, description: *mut *mut u16, entropy: *const Blob, reserved: *const u8, prompt: *const u8, flags: u32, output: *mut Blob) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(p: *mut u8) -> *mut u8;
    }
    const NO_UI: u32 = 1;
    let input = Blob { len: u32::try_from(data.len())?, data: data.as_ptr().cast_mut() };
    let mut out = Blob { len: 0, data: std::ptr::null_mut() };
    // SAFETY: `input` borrows `data` for the call, optional arguments are null, and on success the
    // system allocates `out`, which is copied before being freed exactly once.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), NO_UI, &mut out)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), NO_UI, &mut out)
        };
        anyhow::ensure!(ok != 0 && !out.data.is_null(), "Windows data protection failed: {}", std::io::Error::last_os_error());
        let v = std::slice::from_raw_parts(out.data, out.len as usize).to_vec();
        LocalFree(out.data);
        Ok(v)
    }
}
