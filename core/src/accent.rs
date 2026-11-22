//! The UI's one accent colour: the Windows accent, or a built-in.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accent {
    Windows,
    Copper,
    Blue,
    Mint,
    Violet,
}

impl Accent {
    /// Settings order: the Windows accent first, then the built-ins.
    pub const ALL: [Accent; 5] = [Self::Windows, Self::Copper, Self::Blue, Self::Mint, Self::Violet];

    /// Reads `[appearance] accent`. Anything unrecognised is the Windows
    /// accent, the default; callers log when that happens.
    pub fn parse(text: &str) -> Accent {
        Self::ALL
            .into_iter()
            .find(|accent| accent.id().eq_ignore_ascii_case(text.trim()))
            .unwrap_or(Self::Windows)
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Copper => "copper",
            Self::Blue => "blue",
            Self::Mint => "mint",
            Self::Violet => "violet",
        }
    }

    /// `0xRRGGBB`, or `None` for the Windows accent, which is read live.
    pub fn builtin_rgb(self) -> Option<u32> {
        match self {
            Self::Windows => None,
            Self::Copper => Some(0xf0a274),
            Self::Blue => Some(0x5c9dff),
            Self::Mint => Some(0x4fd1a5),
            Self::Violet => Some(0xa78bfa),
        }
    }
}

/// The colour to paint with, `0xRRGGBB`. `windows_accent` is only asked
/// for the Windows choice; if it can't answer, copper stands in.
pub fn resolve(accent: Accent, windows_accent: impl FnOnce() -> Option<u32>) -> u32 {
    accent
        .builtin_rgb()
        .or_else(windows_accent)
        .unwrap_or(0xf0a274)
}

/// The Windows accent in the lighter shade Windows itself uses on dark
/// surfaces (AccentLight2), so it stays readable on dark glass.
#[cfg(windows)]
pub fn windows_accent() -> Option<u32> {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    let colour = UISettings::new().ok()?.GetColorValue(UIColorType::AccentLight2).ok()?;
    Some(u32::from(colour.R) << 16 | u32::from(colour.G) << 8 | u32::from(colour.B))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_are_the_mockups_colours() {
        assert_eq!(Accent::Copper.builtin_rgb(), Some(0xf0a274));
        assert_eq!(Accent::Blue.builtin_rgb(), Some(0x5c9dff));
        assert_eq!(Accent::Mint.builtin_rgb(), Some(0x4fd1a5));
        assert_eq!(Accent::Violet.builtin_rgb(), Some(0xa78bfa));
        assert_eq!(Accent::Windows.builtin_rgb(), None);
    }

    #[test]
    fn unknown_text_means_windows() {
        assert_eq!(Accent::parse("magenta"), Accent::Windows);
        assert_eq!(Accent::parse("Mint"), Accent::Mint);
    }

    #[test]
    fn windows_accent_falls_back_to_copper() {
        assert_eq!(resolve(Accent::Windows, || Some(0x0078d4)), 0x0078d4);
        assert_eq!(resolve(Accent::Windows, || None), 0xf0a274);
        assert_eq!(resolve(Accent::Blue, || panic!("must not ask Windows")), 0x5c9dff);
    }

    #[cfg(windows)]
    #[test]
    fn reads_the_windows_accent() {
        assert!(windows_accent().is_some());
    }

    #[test]
    fn ids_round_trip() {
        for accent in Accent::ALL {
            assert_eq!(Accent::parse(accent.id()), accent);
        }
    }
}
