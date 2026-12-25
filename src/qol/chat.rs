//! Chat log and input: persistent history, tab completion, `[xN]` stacking, clickable spans.

use std::path::PathBuf;
use std::time::Instant;

const MAX_LINES: usize = 1000;
const MAX_HISTORY: usize = 200;

#[derive(Clone, Debug)]
pub struct Line {
    pub sender: String,
    pub text: String,
    pub repeats: u32,
    pub at: Instant,
}

impl Line {
    pub fn display(&self) -> String {
        let body = if self.sender.is_empty() { self.text.clone() } else { format!("<{}> {}", self.sender, self.text) };
        if self.repeats > 1 { format!("{body} §7[x{}]", self.repeats) } else { body }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Span {
    Text(String),
    Link(String),
    Coords([i32; 3]),
}

#[derive(Default)]
pub struct Chat {
    pub lines: Vec<Line>,
    pub input: String,
    pub open: bool,
    /// Completions for the current word, cycled with Tab.
    pub suggestions: Vec<String>,
    suggestion: usize,
    completing: Option<String>,
    history: Vec<String>,
    cursor: Option<usize>,
    draft: String,
    file: Option<PathBuf>,
}

impl Chat {
    pub fn with_history(file: PathBuf) -> Self {
        let history = std::fs::read_to_string(&file).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
        Self { history, file: Some(file), ..Self::default() }
    }

    pub fn push(&mut self, sender: &str, text: &str) {
        if let Some(last) = self.lines.last_mut()
            && last.sender == sender
            && last.text == text
        {
            last.repeats += 1;
            last.at = Instant::now();
            return;
        }
        self.lines.push(Line { sender: sender.into(), text: text.into(), repeats: 1, at: Instant::now() });
        if self.lines.len() > MAX_LINES {
            self.lines.drain(..self.lines.len() - MAX_LINES);
        }
    }
    pub fn info(&mut self, text: impl AsRef<str>) {
        self.push("", text.as_ref());
    }

    /// Takes the typed line and records it in the persistent history.
    pub fn submit(&mut self) -> Option<String> {
        self.open = false;
        self.cursor = None;
        self.completing = None;
        let text = std::mem::take(&mut self.input).trim().to_string();
        if text.is_empty() {
            return None;
        }
        if self.history.last() != Some(&text) {
            self.history.push(text.clone());
            if self.history.len() > MAX_HISTORY {
                self.history.remove(0);
            }
            if let Some(f) = &self.file
                && let Err(e) = crate::storage::paths::write_atomic(f, self.history.join("\n").as_bytes())
            {
                log::warn!("chat history not saved: {e}");
            }
        }
        Some(text)
    }

    /// Up (`true`) and Down through history; the unfinished draft is kept at the end.
    pub fn browse(&mut self, up: bool) {
        let len = self.history.len();
        let next = match (self.cursor, up) {
            (None, true) if len > 0 => {
                self.draft = self.input.clone();
                Some(len - 1)
            }
            (Some(i), true) => Some(i.saturating_sub(1)),
            (Some(i), false) if i + 1 < len => Some(i + 1),
            (Some(_), false) => {
                self.input = std::mem::take(&mut self.draft);
                self.cursor = None;
                return;
            }
            _ => return,
        };
        self.cursor = next;
        if let Some(i) = next {
            self.input = self.history[i].clone();
        }
    }

    pub fn edited(&mut self) {
        self.completing = None;
        self.suggestions.clear();
    }

    /// Completes commands in first position and player names elsewhere.
    pub fn complete(&mut self, commands: &[String], players: &[String]) {
        if self.completing.is_none() {
            let start = self.input.rfind(' ').map_or(0, |i| i + 1);
            let word = self.input[start..].to_lowercase();
            let pool: Vec<String> = if start == 0 && word.starts_with('/') {
                commands.iter().map(|c| format!("/{c}")).collect()
            } else {
                players.to_vec()
            };
            self.suggestions = pool.into_iter().filter(|c| c.to_lowercase().starts_with(&word)).collect();
            self.suggestions.sort();
            self.suggestions.dedup();
            self.completing = Some(self.input[..start].to_string());
            self.suggestion = 0;
        } else if !self.suggestions.is_empty() {
            self.suggestion = (self.suggestion + 1) % self.suggestions.len();
        }
        if let (Some(base), Some(s)) = (&self.completing, self.suggestions.get(self.suggestion)) {
            self.input = format!("{base}{s}");
        }
    }
}

/// Splits a message into text, `http(s)` links and `x y z` coordinate triples.
pub fn spans(text: &str) -> Vec<Span> {
    let words: Vec<&str> = text.split(' ').collect();
    let mut out: Vec<Span> = Vec::new();
    let push_text = |out: &mut Vec<Span>, s: &str| match out.last_mut() {
        Some(Span::Text(t)) => t.push_str(s),
        _ => out.push(Span::Text(s.into())),
    };
    let coord = |w: &str| w.trim_matches(|c: char| ",;()[]".contains(c)).parse::<i32>().ok().filter(|v| v.abs() <= 30_000_000);
    let mut i = 0;
    while i < words.len() {
        if i > 0 {
            push_text(&mut out, " ");
        }
        if let (Some(x), Some(y), Some(z)) = (coord(words[i]), words.get(i + 1).and_then(|w| coord(w)), words.get(i + 2).and_then(|w| coord(w))) {
            out.push(Span::Coords([x, y, z]));
            i += 3;
            continue;
        }
        if words[i].starts_with("https://") || words[i].starts_with("http://") {
            out.push(Span::Link(words[i].into()));
        } else {
            push_text(&mut out, words[i]);
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacks_repeats() {
        let mut c = Chat::default();
        (0..3).for_each(|_| c.push("a", "hi"));
        c.push("b", "hi");
        assert_eq!(c.lines.len(), 2);
        assert!(c.lines[0].display().contains("[x3]"));
    }

    #[test]
    fn history_and_completion() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("h.txt");
        let mut c = Chat::with_history(f.clone());
        c.input = "/time set day".into();
        c.submit();
        c.input = "draft".into();
        c.browse(true);
        assert_eq!(c.input, "/time set day");
        c.browse(false);
        assert_eq!(c.input, "draft");
        assert_eq!(Chat::with_history(f).history, vec!["/time set day"]);
        c.input = "/t".into();
        let cmds = ["time".to_string(), "tp".into(), "give".into()];
        c.complete(&cmds, &[]);
        assert_eq!(c.input, "/time");
        c.complete(&cmds, &[]);
        assert_eq!(c.input, "/tp");
        c.edited();
        c.input = "hey al".into();
        c.complete(&cmds, &["Alex".into()]);
        assert_eq!(c.input, "hey Alex");
    }

    #[test]
    fn finds_links_and_coords() {
        let s = spans("base at 10 64 -20 see https://a.b/c ok");
        assert_eq!(
            s,
            vec![
                Span::Text("base at ".into()),
                Span::Coords([10, 64, -20]),
                Span::Text(" see ".into()),
                Span::Link("https://a.b/c".into()),
                Span::Text(" ok".into())
            ]
        );
    }
}
