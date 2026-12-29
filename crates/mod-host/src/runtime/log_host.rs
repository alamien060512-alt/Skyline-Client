//! The ungated `log` interface: a mod's own lines in the client log.

use super::{State, cinnabar::extension::log};

/// Lines one callback may write; later ones are dropped.
const MAX_LOG_LINES: u32 = 16;
/// Bytes of one line that are written.
const MAX_LOG_BYTES: usize = 1024;

/// One printable line of at most `MAX_LOG_BYTES`, so a mod cannot forge other log lines.
fn line(message: &str) -> String {
    let mut end = message.len().min(MAX_LOG_BYTES);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    message[..end]
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

impl log::Host for State {
    fn write(&mut self, level: log::Level, message: String) -> wasmtime::Result<()> {
        if self.log_lines >= MAX_LOG_LINES {
            return Ok(());
        }
        self.log_lines += 1;
        let message = line(&message);
        match level {
            log::Level::Info => tracing::info!(target: "mod", "{message}"),
            log::Level::Warning => tracing::warn!(target: "mod", "{message}"),
            log::Level::Error => tracing::error!(target: "mod", "{message}"),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_cannot_break_into_more_lines_or_grow_without_bound() {
        assert_eq!(line("a\nb\u{1b}[31m"), "a b [31m");
        let long = "é".repeat(MAX_LOG_BYTES);
        assert_eq!(line(&long).len(), MAX_LOG_BYTES);
        let odd = format!("a{long}");
        assert_eq!(line(&odd).len(), MAX_LOG_BYTES - 1);
    }
}
