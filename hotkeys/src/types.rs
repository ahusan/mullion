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

use std::fmt;
use std::str::FromStr;

/// A modifier set plus one trigger key, as it appears in `config.toml`:
/// `"Ctrl+Alt+Win+Left"`.
///
/// `vkey` is a plain Win32 virtual-key code rather than a `windows-rs`
/// type, so this whole file stays pure data and testable on any host - see
/// this module's note on `Modifiers`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub modifiers: Modifiers,
    pub vkey: u32,
}

impl Binding {
    pub const fn new(modifiers: Modifiers, vkey: u32) -> Self {
        Self { modifiers, vkey }
    }
}

/// Every key a binding may name, paired with its virtual-key code. The
/// table is the single source of truth for both parsing and display, so
/// the two cannot drift - a round-trip test walks all of it.
#[rustfmt::skip]
pub(crate) const KEY_NAMES: &[(&str, u32)] = &[
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("Tab", 0x09),
    ("Space", 0x20),
    ("Enter", 0x0D),
    ("Esc", 0x1B),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("A", 0x41), ("B", 0x42), ("C", 0x43), ("D", 0x44), ("E", 0x45),
    ("F", 0x46), ("G", 0x47), ("H", 0x48), ("I", 0x49), ("J", 0x4A),
    ("K", 0x4B), ("L", 0x4C), ("M", 0x4D), ("N", 0x4E), ("O", 0x4F),
    ("P", 0x50), ("Q", 0x51), ("R", 0x52), ("S", 0x53), ("T", 0x54),
    ("U", 0x55), ("V", 0x56), ("W", 0x57), ("X", 0x58), ("Y", 0x59),
    ("Z", 0x5A),
    ("0", 0x30), ("1", 0x31), ("2", 0x32), ("3", 0x33), ("4", 0x34),
    ("5", 0x35), ("6", 0x36), ("7", 0x37), ("8", 0x38), ("9", 0x39),
    ("F1", 0x70), ("F2", 0x71), ("F3", 0x72), ("F4", 0x73),
    ("F5", 0x74), ("F6", 0x75), ("F7", 0x76), ("F8", 0x77),
    ("F9", 0x78), ("F10", 0x79), ("F11", 0x7A), ("F12", 0x7B),
];

fn vkey_for(name: &str) -> Option<u32> {
    KEY_NAMES
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
        .map(|(_, vkey)| *vkey)
}

fn name_for(vkey: u32) -> Option<&'static str> {
    KEY_NAMES
        .iter()
        .find(|(_, candidate)| *candidate == vkey)
        .map(|(name, _)| *name)
}

impl FromStr for Binding {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut modifiers = Modifiers::NONE;
        let mut vkey = None;

        for token in text.split('+') {
            let token = token.trim();
            if token.is_empty() {
                return Err(format!("empty component in binding {text:?}"));
            }
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => modifiers.ctrl = true,
                "alt" => modifiers.alt = true,
                "shift" => modifiers.shift = true,
                "win" | "super" | "meta" => modifiers.win = true,
                _ => {
                    if vkey.is_some() {
                        return Err(format!("binding {text:?} names more than one key"));
                    }
                    vkey = Some(
                        vkey_for(token)
                            .ok_or_else(|| format!("unknown key {token:?} in binding {text:?}"))?,
                    );
                }
            }
        }

        match vkey {
            Some(vkey) => Ok(Self { modifiers, vkey }),
            None => Err(format!("binding {text:?} has no key, only modifiers")),
        }
    }
}

impl fmt::Display for Binding {
    /// Always Ctrl, Alt, Shift, Win, key - a fixed order, so a binding read
    /// from the config file and one built in code render identically.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (enabled, label) in [
            (self.modifiers.ctrl, "Ctrl"),
            (self.modifiers.alt, "Alt"),
            (self.modifiers.shift, "Shift"),
            (self.modifiers.win, "Win"),
        ] {
            if enabled {
                write!(f, "{label}+")?;
            }
        }
        match name_for(self.vkey) {
            Some(name) => f.write_str(name),
            None => write!(f, "0x{:02X}", self.vkey),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_default_snap_binding() {
        let binding: Binding = "Ctrl+Alt+Win+Left".parse().unwrap();
        assert_eq!(binding.modifiers, Modifiers::ctrl_alt_win());
        assert_eq!(binding.vkey, 0x25);
    }

    #[test]
    fn parses_a_letter_key() {
        let binding: Binding = "Ctrl+Alt+Win+C".parse().unwrap();
        assert_eq!(binding.vkey, 0x43);
    }

    #[test]
    fn is_case_and_space_insensitive() {
        let spaced: Binding = " ctrl + ALT + win + tab ".parse().unwrap();
        assert_eq!(spaced, "Ctrl+Alt+Win+Tab".parse::<Binding>().unwrap());
    }

    #[test]
    fn every_known_key_round_trips_through_display() {
        for (name, _) in KEY_NAMES {
            let text = format!("Ctrl+{name}");
            let parsed: Binding = text.parse().unwrap();
            assert_eq!(
                parsed.to_string(),
                text,
                "{name} did not survive a parse/display round trip"
            );
        }
    }

    #[test]
    fn display_orders_modifiers_consistently() {
        let binding = Binding::new(Modifiers::ctrl_alt_win(), 0x25);
        assert_eq!(binding.to_string(), "Ctrl+Alt+Win+Left");
    }

    #[test]
    fn rejects_an_empty_string() {
        assert!("".parse::<Binding>().is_err());
    }

    #[test]
    fn rejects_a_binding_with_no_key() {
        let error = "Ctrl+Alt".parse::<Binding>().unwrap_err();
        assert!(error.contains("no key"), "unhelpful error: {error}");
    }

    #[test]
    fn rejects_an_unknown_key_name() {
        let error = "Ctrl+Banana".parse::<Binding>().unwrap_err();
        assert!(error.contains("Banana"), "the error must name the bad token");
    }

    #[test]
    fn rejects_two_keys() {
        assert!("Ctrl+A+B".parse::<Binding>().is_err());
    }
}
