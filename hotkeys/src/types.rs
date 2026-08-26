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

    pub const fn alt_win() -> Self {
        Self {
            alt: true,
            ctrl: false,
            shift: false,
            win: true,
        }
    }
}
