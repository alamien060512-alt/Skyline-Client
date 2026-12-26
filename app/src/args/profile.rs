//! `--profile`: a launch whose user data lives apart from the default install's.

use anyhow::Context;
use launcher::install_layout::InstallLayout;

/// Longest profile name, well inside every platform's file name limit.
pub(super) const MAX_NAME_LENGTH: usize = 32;

/// Whether `name` is safe as one folder name on every platform.
pub(super) fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME_LENGTH).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// Moves this process's user data, and that of every child it starts, to the named profile.
///
/// # Safety
///
/// Changes the environment, so on Unix no other thread may be running.
pub unsafe fn use_profile(name: &str) -> anyhow::Result<()> {
    let layout = InstallLayout::discover().context("resolve the install layout")?;
    let root = std::path::absolute(layout.user_data_root.join("profiles").join(name))
        .context("resolve the profile folder")?;
    // SAFETY: the caller guarantees that no other thread reads the environment.
    unsafe { std::env::set_var(render_api::USER_ROOT_ENV, root) };
    Ok(())
}
