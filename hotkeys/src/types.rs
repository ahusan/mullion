/// Modifier keys held alongside the trigger key. Plain data - no
/// `windows-rs` types leak into the public API so this crate's signatures
/// stay usable (if not functional) on any host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub win: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        alt: false,
        ctrl: false,
        shift: false,
        win: false,
    };

    /// Three modifiers held at once (vs. the usual one or two) meaningfully
    /// cuts collision risk with other apps' global hotkeys - e.g. RGB/
    /// keyboard software commonly binds plain Alt+Arrow or Win+Arrow for
    /// lighting profiles.
    pub const fn ctrl_alt_win() -> Self {
        Self {
            alt: true,
            ctrl: true,
            shift: false,
            win: true,
        }
    }
}
