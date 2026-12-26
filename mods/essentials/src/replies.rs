//! Chat lines sent when a game starts or ends.

use crate::config::Profile;
use crate::module;
use crate::modules::{GG, GL};
use std::collections::VecDeque;

/// Seconds between the announcement and the message, so it does not land before the results.
const DELAY: f64 = 1.0;
/// Seconds in which further announcements belong to the same game.
const QUIET: f64 = 30.0;

/// Words servers announce a finished game with, in lower case without style codes.
const ENDED: [&str; 6] = [
    "game over",
    "won the game",
    "wins the game",
    "has won the",
    "winner:",
    "victory!",
];
const STARTED: [&str; 4] = [
    "the game has started",
    "game started",
    "the match has begun",
    "the game has begun",
];

/// A line to send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Chat(&'static str),
    Tip,
}

/// The messages waiting to be sent, and when each kind was last triggered.
#[derive(Debug, Default)]
pub struct Replies {
    waiting: VecDeque<(f64, Line)>,
    ended: Option<f64>,
    started: Option<f64>,
}

impl Replies {
    /// Queues the messages `profile` sends for the received line `text`.
    pub fn heard(&mut self, now: f64, text: &str, profile: &Profile) {
        let text = plain(text);
        if from_player(&text) {
            return;
        }
        let says = |words: &[&str]| words.iter().any(|word| text.contains(word));
        if says(&ENDED) && fresh(&mut self.ended, now) {
            if profile.flag(module!("auto_gg", "gg")) {
                let line = GG[profile.choice(module!("auto_gg", "gg_text"))];
                self.waiting.push_back((now + DELAY, Line::Chat(line)));
            }
            if profile.flag(module!("auto_gg", "tip")) {
                self.waiting.push_back((now + 2.0 * DELAY, Line::Tip));
            }
        } else if says(&STARTED)
            && fresh(&mut self.started, now)
            && profile.flag(module!("auto_gg", "gl"))
        {
            let line = GL[profile.choice(module!("auto_gg", "gl_text"))];
            self.waiting.push_back((now + DELAY, Line::Chat(line)));
        }
    }

    /// Takes the next line whose time has come.
    pub fn due(&mut self, now: f64) -> Option<Line> {
        let (at, _) = self.waiting.front()?;
        (*at <= now)
            .then(|| self.waiting.pop_front())
            .flatten()
            .map(|(_, line)| line)
    }
}

/// Whether the announcement at `now` is the first of its game, which `last` then remembers.
fn fresh(last: &mut Option<f64>, now: f64) -> bool {
    let first = last.is_none_or(|at| now - at > QUIET);
    if first {
        *last = Some(now);
    }
    first
}

/// Lower case text without style codes.
fn plain(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        if letter == '\u{a7}' {
            letters.next();
        } else {
            shown.extend(letter.to_lowercase());
        }
    }
    shown
}

/// Whether a line looks like a player talking: `<name> text`, or one or two words and a colon.
/// A winner announced as `winner: name` is not.
fn from_player(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with('<')
        || text.split_once(": ").is_some_and(|(name, _)| {
            name.split_whitespace().count() <= 3 && !name.ends_with("winner")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Value;

    fn all_on() -> Profile {
        let mut profile = Profile::default();
        let module = module!("auto_gg");
        profile.state_mut(module).enabled = true;
        for option in ["gg", "gl", "tip"] {
            let option = crate::modules::option(module, option);
            profile.state_mut(module).values[option] = Value::Bool(true);
        }
        profile
    }

    #[test]
    fn a_finished_game_is_answered_once() {
        let (mut replies, profile) = (Replies::default(), all_on());
        replies.heard(10.0, "\u{a7}c\u{a7}lGame \u{a7}rOVER!", &profile);
        replies.heard(10.5, "Red has won the game!", &profile);
        assert_eq!(replies.due(10.5), None);
        assert_eq!(replies.due(11.0), Some(Line::Chat(GG[0])));
        assert_eq!(replies.due(11.0), None);
        assert_eq!(replies.due(12.0), Some(Line::Tip));
        assert_eq!(replies.due(60.0), None);
        replies.heard(60.0, "Winner: Steve", &profile);
        assert_eq!(replies.due(61.0), Some(Line::Chat(GG[0])));
    }

    #[test]
    fn a_started_game_is_answered_and_players_are_not() {
        let (mut replies, profile) = (Replies::default(), all_on());
        for line in ["<Steve> game over", "[MVP] Steve: victory!", "Steve joined"] {
            replies.heard(0.0, line, &profile);
        }
        assert_eq!(replies.due(100.0), None);
        replies.heard(100.0, "The game has started!", &profile);
        assert_eq!(replies.due(101.0), Some(Line::Chat(GL[0])));
    }

    #[test]
    fn only_chosen_messages_are_sent() {
        let mut replies = Replies::default();
        let profile = Profile::default();
        replies.heard(0.0, "The game has started!", &profile);
        assert_eq!(replies.due(5.0), None);
        replies.heard(5.0, "Game over!", &profile);
        assert_eq!(replies.due(6.0), Some(Line::Chat(GG[0])));
        assert_eq!(replies.due(60.0), None);
    }
}
