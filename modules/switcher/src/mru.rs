// Only constructed/consumed from win32.rs, which is cfg(windows)-gated -
// genuinely unused elsewhere outside this module's own tests.
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::VecDeque;

/// Bounds ongoing growth in `promote()` as new windows get focused over a
/// long session. Deliberately NOT applied to `seed()`: that's a one-time
/// snapshot of every currently-open switchable window, and truncating it
/// would silently drop real, currently-open windows a user could reasonably
/// expect to switch to - it doesn't matter how many there are, holding onto
/// a list of window handles is cheap.
const MAX_TRACKED: usize = 32;

/// Most-recently-used order of window handles (as raw `HWND` values). Index
/// 0 is the current foreground window; index 1 is "the one to switch back
/// to". Pure data structure - no OS calls - so it's host-testable; the
/// caller (win32.rs) supplies real handle values and an `is_valid` check.
pub struct MruList {
    order: VecDeque<isize>,
}

impl MruList {
    pub fn new() -> Self {
        Self {
            order: VecDeque::new(),
        }
    }

    /// Adds windows discovered by an initial enumeration, without disturbing
    /// the order of anything already tracked (e.g. from foreground events
    /// that arrived before enumeration finished).
    pub fn seed(&mut self, ids: impl IntoIterator<Item = isize>) {
        for id in ids {
            if !self.order.contains(&id) {
                self.order.push_back(id);
            }
        }
    }

    /// Moves `id` to the front (it just became the foreground window),
    /// inserting it if new.
    pub fn promote(&mut self, id: isize) {
        self.order.retain(|&existing| existing != id);
        self.order.push_front(id);
        self.order.truncate(MAX_TRACKED);
    }

    #[cfg(debug_assertions)]
    pub fn debug_entries(&self) -> impl Iterator<Item = isize> + '_ {
        self.order.iter().copied()
    }

    /// The window `offset` steps past the current foreground window
    /// (`offset` 0 is "the very next one"), wrapping around, and skipping
    /// (and discarding) any entries `is_valid` rejects - e.g. windows that
    /// have since closed. `offset` lets repeated switch presses walk deeper
    /// into history instead of always landing back on the same entry - see
    /// win32.rs's `cycle_offset`, which only resets on a genuine external
    /// focus change, not one this module caused itself.
    pub fn nth_target(&mut self, offset: usize, is_valid: impl Fn(isize) -> bool) -> Option<isize> {
        loop {
            let candidate_count = self.order.len().saturating_sub(1);
            if candidate_count == 0 {
                return None;
            }
            let index = 1 + (offset % candidate_count);
            if is_valid(self.order[index]) {
                return Some(self.order[index]);
            }
            self.order.remove(index);
        }
    }
}

impl Default for MruList {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_does_not_reorder_existing_entries() {
        let mut mru = MruList::new();
        mru.promote(1);
        mru.seed([2, 3]);
        assert_eq!(mru.order, VecDeque::from([1, 2, 3]));
    }

    #[test]
    fn seed_does_not_truncate_even_past_max_tracked() {
        let mut mru = MruList::new();
        let many: Vec<isize> = (1..=(MAX_TRACKED as isize + 5)).collect();
        mru.seed(many.clone());
        assert_eq!(mru.order, VecDeque::from(many));
    }

    #[test]
    fn promote_moves_existing_entry_to_front() {
        let mut mru = MruList::new();
        mru.seed([1, 2, 3]);
        mru.promote(3);
        assert_eq!(mru.order, VecDeque::from([3, 1, 2]));
    }

    #[test]
    fn offset_zero_is_the_second_entry() {
        let mut mru = MruList::new();
        mru.seed([1, 2, 3]);
        assert_eq!(mru.nth_target(0, |_| true), Some(2));
    }

    #[test]
    fn increasing_offset_walks_deeper_into_history() {
        let mut mru = MruList::new();
        mru.seed([1, 2, 3, 4]);
        assert_eq!(mru.nth_target(0, |_| true), Some(2));
        assert_eq!(mru.nth_target(1, |_| true), Some(3));
        assert_eq!(mru.nth_target(2, |_| true), Some(4));
    }

    #[test]
    fn offset_wraps_around() {
        let mut mru = MruList::new();
        mru.seed([1, 2, 3]);
        // Only 2 candidates (2 and 3) besides the current window (1).
        assert_eq!(mru.nth_target(2, |_| true), Some(2));
    }

    #[test]
    fn nth_target_skips_and_discards_invalid_entries() {
        let mut mru = MruList::new();
        mru.seed([1, 2, 3]);
        // 2 is stale (window closed); should be dropped and skipped over.
        assert_eq!(mru.nth_target(0, |id| id != 2), Some(3));
        assert_eq!(mru.order, VecDeque::from([1, 3]));
    }

    #[test]
    fn nth_target_is_none_with_fewer_than_two_windows() {
        let mut mru = MruList::new();
        mru.seed([1]);
        assert_eq!(mru.nth_target(0, |_| true), None);
    }
}
