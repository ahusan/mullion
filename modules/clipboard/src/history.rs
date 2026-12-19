use std::collections::VecDeque;

/// What a history entry holds. An image's pixels live on disk as
/// `<id>.png` (see `store`); only what the list and the limits need is here.
#[derive(Debug, Clone, PartialEq)]
pub enum EntryKind {
    Text(String),
    Image {
        /// `image_codec::pixel_hash`: equal pictures, equal hash.
        hash: u64,
        width: u32,
        height: u32,
        /// Size of `<id>.png`, for the total image cap.
        png_bytes: u64,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: u64,
    /// Unix seconds.
    pub copied_at: u64,
    pub kind: EntryKind,
}

impl Entry {
    fn is_image(&self) -> bool {
        matches!(self.kind, EntryKind::Image { .. })
    }

    fn png_bytes(&self) -> u64 {
        match self.kind {
            EntryKind::Image { png_bytes, .. } => png_bytes,
            EntryKind::Text(_) => 0,
        }
    }

    fn same_content(&self, other: &Entry) -> bool {
        match (&self.kind, &other.kind) {
            (EntryKind::Text(a), EntryKind::Text(b)) => a == b,
            (EntryKind::Image { hash: a, .. }, EntryKind::Image { hash: b, .. }) => a == b,
            _ => false,
        }
    }
}

/// Image files together may take up to this much disk (500 MB); past it the
/// oldest images go first.
pub const IMAGE_BYTES_CAP: u64 = 524_288_000;

/// Bounded, newest-first clipboard history of text and images. Pure logic,
/// no OS dependency, so it's testable on any host.
pub struct ClipboardHistory {
    capacity: usize,
    entries: VecDeque<Entry>,
    generation: u64,
}

impl ClipboardHistory {
    pub fn new(capacity: usize) -> Self {
        Self::from_entries(capacity, Vec::new())
    }

    /// History loaded from disk, newest first. Trimmed to `capacity` if the
    /// setting shrank since it was saved.
    pub fn from_entries(capacity: usize, entries: Vec<Entry>) -> Self {
        let mut entries: VecDeque<Entry> = entries.into();
        entries.truncate(capacity);
        Self { capacity, entries, generation: 0 }
    }

    /// Adds a new copy at the top. The same text, or the same picture,
    /// copied again replaces its old entry rather than repeating. Returns
    /// the ids of image entries that left the history (replaced, over the
    /// count, or over `IMAGE_BYTES_CAP`), whose files the caller deletes.
    pub fn push(&mut self, entry: Entry) -> Vec<u64> {
        if matches!(&entry.kind, EntryKind::Text(text) if text.is_empty()) {
            return Vec::new();
        }
        let mut gone = Vec::new();
        if let Some(at) = self.entries.iter().position(|e| e.same_content(&entry)) {
            if let Some(old) = self.entries.remove(at) {
                if old.is_image() {
                    gone.push(old.id);
                }
            }
        }
        self.entries.push_front(entry);
        while self.entries.len() > self.capacity {
            if let Some(old) = self.entries.pop_back() {
                if old.is_image() {
                    gone.push(old.id);
                }
            }
        }
        while self.entries.iter().map(Entry::png_bytes).sum::<u64>() > IMAGE_BYTES_CAP {
            let Some(oldest) = self.entries.iter().rposition(Entry::is_image) else { break };
            if let Some(old) = self.entries.remove(oldest) {
                gone.push(old.id);
            }
        }
        self.generation += 1;
        gone
    }

    /// Moves entry `id` to the top, as copied at `now`. False if it's gone.
    pub fn promote(&mut self, id: u64, now: u64) -> bool {
        let Some(at) = self.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        if let Some(mut entry) = self.entries.remove(at) {
            entry.copied_at = now;
            self.entries.push_front(entry);
        }
        self.generation += 1;
        true
    }

    /// Takes entry `id` out of the history; `None` if it isn't there.
    /// An image's files are the caller's to delete.
    pub fn remove(&mut self, id: u64) -> Option<Entry> {
        let at = self.entries.iter().position(|e| e.id == id)?;
        self.generation += 1;
        self.entries.remove(at)
    }

    /// The image entries showing the picture with pixel hash `hash`.
    pub fn ids_with_hash(&self, hash: u64) -> Vec<u64> {
        self.entries
            .iter()
            .filter(|e| matches!(e.kind, EntryKind::Image { hash: h, .. } if h == hash))
            .map(|e| e.id)
            .collect()
    }

    pub fn entries(&self) -> &VecDeque<Entry> {
        &self.entries
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Text entries containing `query`, ignoring case. An empty query
    /// returns everything, images included.
    pub fn search(&self, query: &str) -> Vec<&Entry> {
        if query.is_empty() {
            return self.entries.iter().collect();
        }
        let query = query.to_lowercase();
        self.entries
            .iter()
            .filter(|e| matches!(&e.kind, EntryKind::Text(text) if text.to_lowercase().contains(&query)))
            .collect()
    }

    /// Empties the history; returns the image ids whose files to delete.
    pub fn clear(&mut self) -> Vec<u64> {
        let images = self.entries.iter().filter(|e| e.is_image()).map(|e| e.id).collect();
        self.entries.clear();
        self.generation += 1;
        images
    }

    /// Changes on every change to the entries, so a reader can skip
    /// rebuilding what it showed last time.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// A fresh id: `now_millis`, or one past the newest id if the clock
    /// hasn't moved on (two copies in the same millisecond, a clock change).
    pub fn next_id(&self, now_millis: u64) -> u64 {
        let highest = self.entries.iter().map(|e| e.id).max();
        highest.map_or(now_millis, |h| now_millis.max(h + 1))
    }
}

/// "just now", "2m ago", "2h ago", "3d ago": how long before `now` a copy
/// was made, both in unix seconds. A time in the future reads "just now".
pub fn relative_time(now: u64, then: u64) -> String {
    match now.saturating_sub(then) {
        s if s < 60 => "just now".to_string(),
        s if s < 3600 => format!("{}m ago", s / 60),
        s if s < 86_400 => format!("{}h ago", s / 3600),
        s => format!("{}d ago", s / 86_400),
    }
}

/// The registered formats apps add to say "keep this copy out of history".
/// Password managers set them; Windows' own clipboard history honours them.
pub const PRIVACY_FORMATS: [&str; 3] = [
    "ExcludeClipboardContentFromMonitorProcessing",
    "Clipboard Viewer Ignore",
    "CanIncludeInClipboardHistory",
];

/// True when a copy must not be recorded at all. `formats` holds the
/// privacy formats present on the clipboard, with the DWORD value for
/// `CanIncludeInClipboardHistory` (0 means "don't"). A flag we couldn't
/// read counts as "don't": privacy fails closed.
pub fn is_private(formats: &[(&str, Option<u32>)]) -> bool {
    formats.iter().any(|&(name, value)| match name {
        "CanIncludeInClipboardHistory" => value.is_none_or(|v| v == 0),
        _ => PRIVACY_FORMATS.contains(&name),
    })
}

/// Formats Excel and LibreOffice Calc put on a cell copy, beside the text
/// and a picture of the cells.
pub const SPREADSHEET_FORMATS: &[&str] = &["Csv", "Biff5", "Biff8", "Biff12", "XML Spreadsheet"];

/// True when a copy is spreadsheet cells: it records as text (searchable,
/// pastes back as data), not as the picture the app adds beside it.
pub fn is_spreadsheet_copy(formats: &[&str]) -> bool {
    formats.iter().any(|f| SPREADSHEET_FORMATS.contains(f))
}

/// A single-line, length-capped preview of a clipboard entry - collapses
/// every run of whitespace (including embedded newlines) into a single
/// space, so a many-line paste can't blow out a fixed-height list row.
///
/// Walks only as far as it shows, so a 50 MB log costs what 160 chars do.
pub fn preview(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    for (i, word) in text.split_whitespace().enumerate() {
        let separator = if i == 0 { "" } else { " " };
        for ch in separator.chars().chain(word.chars()) {
            if count == max_chars {
                out.push('\u{2026}');
                return out;
            }
            out.push(ch);
            count += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(id: u64, s: &str) -> Entry {
        Entry { id, copied_at: id, kind: EntryKind::Text(s.into()) }
    }

    fn image(id: u64, hash: u64, png_bytes: u64) -> Entry {
        Entry { id, copied_at: id, kind: EntryKind::Image { hash, width: 4, height: 3, png_bytes } }
    }

    fn ids(history: &ClipboardHistory) -> Vec<u64> {
        history.entries().iter().map(|e| e.id).collect()
    }

    #[test]
    fn removes_one_entry_by_id() {
        let mut h = ClipboardHistory::new(10);
        h.push(text(1, "a"));
        h.push(text(2, "b"));
        let g = h.generation();
        assert_eq!(h.remove(1).map(|e| e.id), Some(1));
        assert_eq!(ids(&h), [2]);
        assert!(h.generation() > g);
        assert!(h.remove(1).is_none(), "already gone");
    }

    #[test]
    fn finds_image_entries_by_hash() {
        let mut h = ClipboardHistory::new(10);
        h.push(image(1, 0xabc, 10));
        h.push(text(2, "x"));
        h.push(image(3, 0xdef, 10));
        assert_eq!(h.ids_with_hash(0xabc), [1]);
        assert!(h.ids_with_hash(0x123).is_empty());
    }

    #[test]
    fn duplicate_text_moves_to_the_top() {
        let mut history = ClipboardHistory::new(10);
        history.push(text(1, "a"));
        history.push(text(2, "b"));
        history.push(text(3, "a"));
        assert_eq!(ids(&history), vec![3, 2]);
    }

    #[test]
    fn duplicate_image_matches_by_hash() {
        let mut history = ClipboardHistory::new(10);
        history.push(image(1, 77, 10));
        let evicted = history.push(image(2, 77, 10));
        assert_eq!(ids(&history), vec![2]);
        // The replaced entry's files are the caller's to delete.
        assert_eq!(evicted, vec![1]);
    }

    #[test]
    fn push_evicts_beyond_capacity_and_returns_image_ids() {
        let mut history = ClipboardHistory::new(2);
        history.push(image(1, 9, 10));
        history.push(text(2, "a"));
        assert_eq!(history.push(text(3, "b")), vec![1]);
        assert_eq!(ids(&history), vec![3, 2]);
    }

    #[test]
    fn image_bytes_cap_evicts_oldest_images_first() {
        let mut history = ClipboardHistory::new(10);
        history.push(image(1, 1, IMAGE_BYTES_CAP / 2));
        history.push(text(2, "keep me"));
        history.push(image(3, 3, IMAGE_BYTES_CAP / 2));
        assert_eq!(history.push(image(4, 4, IMAGE_BYTES_CAP / 2)), vec![1]);
        assert_eq!(ids(&history), vec![4, 3, 2]);
    }

    #[test]
    fn promote_moves_an_entry_to_the_top_without_duplicating() {
        let mut history = ClipboardHistory::new(10);
        history.push(text(1, "a"));
        history.push(text(2, "b"));
        assert!(history.promote(1, 99));
        assert_eq!(ids(&history), vec![1, 2]);
        assert_eq!(history.get(1).unwrap().copied_at, 99);
        assert!(!history.promote(42, 100));
    }

    #[test]
    fn search_is_case_insensitive_and_skips_images() {
        let mut history = ClipboardHistory::new(10);
        history.push(text(1, "Hello World"));
        history.push(image(2, 5, 10));
        let found: Vec<u64> = history.search("world").iter().map(|e| e.id).collect();
        assert_eq!(found, vec![1]);
        assert_eq!(history.search("").len(), 2);
    }

    #[test]
    fn clear_returns_every_image_id() {
        let mut history = ClipboardHistory::new(10);
        history.push(image(1, 1, 10));
        history.push(text(2, "a"));
        history.push(image(3, 3, 10));
        let mut cleared = history.clear();
        cleared.sort();
        assert_eq!(cleared, vec![1, 3]);
        assert!(history.entries().is_empty());
    }

    #[test]
    fn generation_bumps_on_every_change() {
        let mut history = ClipboardHistory::new(10);
        let g0 = history.generation();
        history.push(text(1, "a"));
        let g1 = history.generation();
        assert!(g1 > g0);
        history.promote(1, 5);
        let g2 = history.generation();
        assert!(g2 > g1);
        history.promote(99, 5);
        assert_eq!(history.generation(), g2, "a no-op promote changes nothing");
        history.clear();
        assert!(history.generation() > g2);
    }

    #[test]
    fn empty_text_is_ignored() {
        let mut history = ClipboardHistory::new(10);
        let g = history.generation();
        assert!(history.push(text(1, "")).is_empty());
        assert!(history.entries().is_empty());
        assert_eq!(history.generation(), g);
    }

    #[test]
    fn relative_time_reads_like_a_person() {
        assert_eq!(relative_time(1000, 995), "just now");
        assert_eq!(relative_time(1000, 880), "2m ago");
        assert_eq!(relative_time(10_000, 2800), "2h ago");
        assert_eq!(relative_time(300_000, 300_000 - 3 * 86_400), "3d ago");
        assert_eq!(relative_time(1000, 2000), "just now");
    }

    #[test]
    fn private_formats_mean_record_nothing() {
        assert!(is_private(&[("ExcludeClipboardContentFromMonitorProcessing", None)]));
        assert!(is_private(&[("Clipboard Viewer Ignore", None)]));
        assert!(is_private(&[("PNG", None), ("CanIncludeInClipboardHistory", Some(0))]));
        assert!(!is_private(&[("CanIncludeInClipboardHistory", Some(1))]));
        assert!(!is_private(&[("PNG", None)]));
        assert!(!is_private(&[]));
    }

    #[test]
    fn spreadsheet_copies_are_text() {
        assert!(is_spreadsheet_copy(&["Csv"]));
        assert!(is_spreadsheet_copy(&["Biff12", "XML Spreadsheet"]));
        assert!(!is_spreadsheet_copy(&["PNG"]));
        assert!(!is_spreadsheet_copy(&[]));
    }

    #[test]
    fn an_unreadable_history_flag_counts_as_private() {
        assert!(is_private(&[("CanIncludeInClipboardHistory", None)]));
    }

    #[test]
    fn next_id_is_above_every_existing_id() {
        let mut history = ClipboardHistory::new(10);
        assert_eq!(history.next_id(500), 500);
        history.push(text(500, "a"));
        assert_eq!(history.next_id(500), 501);
        assert_eq!(history.next_id(900), 900);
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
}
