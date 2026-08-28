use std::collections::VecDeque;

/// Bounded, most-recent-first clipboard text history. Pure logic, no OS
/// dependency, so it's testable on any host.
pub struct ClipboardHistory {
    capacity: usize,
    entries: VecDeque<String>,
}

impl ClipboardHistory {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: VecDeque::with_capacity(capacity),
        }
    }

    /// Adds a newly-copied string to the front of the history. Ignores empty
    /// text and immediate repeats (e.g. re-copying the same selection).
    pub fn push(&mut self, text: String) {
        if text.is_empty() || self.entries.front().is_some_and(|front| front == &text) {
            return;
        }
        self.entries.push_front(text);
        while self.entries.len() > self.capacity {
            self.entries.pop_back();
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// A single-line, length-capped preview of a clipboard entry - collapses
/// every run of whitespace (including embedded newlines) into a single
/// space, so a many-line paste can't blow out a fixed-height list row.
pub fn preview(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > max_chars {
        let truncated: String = collapsed.chars().take(max_chars).collect();
        format!("{truncated}\u{2026}")
    } else {
        collapsed
    }
}

/// A near-verbatim clipboard entry for display where line breaks should be
/// preserved and shown word-wrapped, unlike `preview`'s single-line
/// collapse - still capped so a genuinely enormous paste doesn't render as
/// an unbounded wall of text.
pub fn display_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() > max_chars {
        let truncated: String = text.chars().take(max_chars).collect();
        format!("{truncated}\u{2026}")
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_entry_comes_first() {
        let mut history = ClipboardHistory::new(10);
        history.push("first".into());
        history.push("second".into());
        assert_eq!(
            history.entries().collect::<Vec<_>>(),
            vec!["second", "first"]
        );
    }

    #[test]
    fn ignores_empty_text() {
        let mut history = ClipboardHistory::new(10);
        history.push(String::new());
        assert!(history.is_empty());
    }

    #[test]
    fn ignores_immediate_repeat() {
        let mut history = ClipboardHistory::new(10);
        history.push("same".into());
        history.push("same".into());
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn evicts_oldest_beyond_capacity() {
        let mut history = ClipboardHistory::new(2);
        history.push("a".into());
        history.push("b".into());
        history.push("c".into());
        assert_eq!(history.entries().collect::<Vec<_>>(), vec!["c", "b"]);
    }

    #[test]
    fn clear_empties_the_history() {
        let mut history = ClipboardHistory::new(10);
        history.push("a".into());
        history.push("b".into());
        history.clear();
        assert!(history.is_empty());
    }

    #[test]
    fn preview_collapses_embedded_newlines_and_whitespace() {
        assert_eq!(preview("first line\nsecond line\n\nthird", 100), "first line second line third");
    }

    #[test]
    fn preview_truncates_long_text_with_an_ellipsis() {
        let text = "a".repeat(50);
        let result = preview(&text, 10);
        assert_eq!(result, format!("{}\u{2026}", "a".repeat(10)));
    }

    #[test]
    fn preview_leaves_short_text_untouched() {
        assert_eq!(preview("short", 100), "short");
    }

    #[test]
    fn display_text_preserves_line_breaks() {
        assert_eq!(display_text("line one\nline two", 100), "line one\nline two");
    }

    #[test]
    fn display_text_truncates_long_text_with_an_ellipsis() {
        let text = "a".repeat(50);
        let result = display_text(&text, 10);
        assert_eq!(result, format!("{}\u{2026}", "a".repeat(10)));
    }
}
