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
}
