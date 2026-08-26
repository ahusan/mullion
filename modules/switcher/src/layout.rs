// Only constructed/consumed from win32.rs, which is cfg(windows)-gated -
// genuinely unused elsewhere outside this module's own tests.
#![cfg_attr(not(windows), allow(dead_code))]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// The largest rect that fits within `available`, preserving `source`'s
/// aspect ratio, centered within `available`. DWM's thumbnail API stretches
/// a source window to exactly fill whatever destination rect you give it -
/// without this, a thumbnail whose window doesn't happen to match the
/// overlay's aspect ratio renders visibly skewed.
pub fn fit_preserving_aspect(available: Size, source: Size) -> Rect {
    if source.width <= 0 || source.height <= 0 || available.width <= 0 || available.height <= 0 {
        return Rect {
            x: 0,
            y: 0,
            width: available.width.max(0),
            height: available.height.max(0),
        };
    }

    let scale = (available.width as f64 / source.width as f64)
        .min(available.height as f64 / source.height as f64);
    let width = (source.width as f64 * scale).round() as i32;
    let height = (source.height as f64 * scale).round() as i32;

    Rect {
        x: (available.width - width) / 2,
        y: (available.height - height) / 2,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_aspect_ratio_fills_available() {
        let fit = fit_preserving_aspect(
            Size {
                width: 336,
                height: 196,
            },
            Size {
                width: 1680,
                height: 980,
            },
        );
        assert_eq!(
            fit,
            Rect {
                x: 0,
                y: 0,
                width: 336,
                height: 196
            }
        );
    }

    #[test]
    fn wide_source_letterboxes_top_and_bottom() {
        // Source is much wider/shorter than available - width is the binding
        // constraint, so vertical bars of empty space appear top and bottom.
        let fit = fit_preserving_aspect(
            Size {
                width: 300,
                height: 300,
            },
            Size {
                width: 1200,
                height: 300,
            },
        );
        assert_eq!(fit.width, 300);
        assert!(fit.height < 300);
        assert_eq!(fit.y, (300 - fit.height) / 2);
        assert_eq!(fit.x, 0);
    }

    #[test]
    fn tall_source_pillarboxes_left_and_right() {
        let fit = fit_preserving_aspect(
            Size {
                width: 300,
                height: 300,
            },
            Size {
                width: 300,
                height: 1200,
            },
        );
        assert_eq!(fit.height, 300);
        assert!(fit.width < 300);
        assert_eq!(fit.x, (300 - fit.width) / 2);
        assert_eq!(fit.y, 0);
    }

    #[test]
    fn non_positive_source_falls_back_to_filling_available() {
        let fit = fit_preserving_aspect(
            Size {
                width: 336,
                height: 196,
            },
            Size {
                width: 0,
                height: 0,
            },
        );
        assert_eq!(
            fit,
            Rect {
                x: 0,
                y: 0,
                width: 336,
                height: 196
            }
        );
    }
}
