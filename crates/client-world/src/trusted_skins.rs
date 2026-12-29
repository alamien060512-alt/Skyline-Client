//! "Only Allow Trusted Skins": other players' untrusted skins draw as the default skin.

use std::sync::atomic::{AtomicBool, Ordering};

use protocol::{PlayerSkin, PlayerSkinUnavailable};

static TRUSTED_ONLY: AtomicBool = AtomicBool::new(false);

/// Applies to roster entries received from now on, so set it before joining.
pub fn set_trusted_skins_only(only: bool) {
    TRUSTED_ONLY.store(only, Ordering::Relaxed);
}

/// The skin to keep for a listed player. The player's own skin is never hidden.
pub(crate) fn shown(skin: &PlayerSkin, trusted: bool, local: bool) -> PlayerSkin {
    choose(skin, trusted, local, TRUSTED_ONLY.load(Ordering::Relaxed))
}

fn choose(skin: &PlayerSkin, trusted: bool, local: bool, trusted_only: bool) -> PlayerSkin {
    if trusted_only && !trusted && !local {
        PlayerSkin::Unavailable(PlayerSkinUnavailable::Untrusted)
    } else {
        skin.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_players_untrusted_skin_is_hidden_and_only_when_asked() {
        let skin = PlayerSkin::Unavailable(PlayerSkinUnavailable::InvalidDimensions);
        let hidden = PlayerSkin::Unavailable(PlayerSkinUnavailable::Untrusted);
        assert_eq!(choose(&skin, false, false, true), hidden);
        for (trusted, local, only) in [
            (true, false, true),
            (false, true, true),
            (false, false, false),
        ] {
            assert_eq!(choose(&skin, trusted, local, only), skin);
        }
    }
}
