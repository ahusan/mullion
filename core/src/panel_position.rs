use std::time::Duration;

const SCREEN_MARGIN: f64 = 8.0;

/// How long after an *automatic* focus-loss dismiss a tray click still
/// counts as "the click that closed the panel" rather than a request to
/// reopen it. See `should_reopen_after_dismiss`.
pub const DISMISS_DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenSize {
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenPoint {
    pub x: f64,
    pub y: f64,
}

/// Computes where to place the panel's top-left corner so it sits just
/// above `tray_rect` (the tray icon's on-screen bounds), centered on the
/// icon horizontally, without running off any edge of `screen_size`.
pub fn compute_panel_position(
    tray_rect: ScreenRect,
    panel_size: ScreenSize,
    screen_size: ScreenSize,
) -> ScreenPoint {
    let center_x = tray_rect.x + tray_rect.width / 2.0;
    let left = center_x - panel_size.width / 2.0;
    let min_left = SCREEN_MARGIN;
    let max_left = screen_size.width - panel_size.width - SCREEN_MARGIN;
    let x = clamp(left, min_left, max_left);

    let top = tray_rect.y - panel_size.height - SCREEN_MARGIN;
    let y = if top < SCREEN_MARGIN { SCREEN_MARGIN } else { top };

    ScreenPoint { x, y }
}

/// Like `f64::clamp`, but returns `max` instead of panicking when `min >
/// max` (happens when the panel is wider than the screen minus margins) -
/// pinning to the smaller of the two bounds is the least-bad fallback.
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}

/// The panel's physical size to feed into `compute_panel_position`.
///
/// `slint::Window::size()` reports 0x0 until the window has been shown at
/// least once - Slint only fills it in from the `resize_event` raised
/// inside `show()`. The panel starts hidden now, so the very first
/// position-then-show would otherwise lay a 0x0 panel out and open it as a
/// sliver in the wrong corner. When `measured` is degenerate, fall back to
/// the logical size the .slint file declares, converted to physical pixels
/// with `scale_factor`.
pub fn resolve_panel_size(
    measured: ScreenSize,
    preferred_logical: ScreenSize,
    scale_factor: f64,
) -> ScreenSize {
    if measured.width > 0.0 && measured.height > 0.0 {
        return measured;
    }
    // A window that has never been shown can report a scale factor of 0
    // too; multiplying by it would collapse the fallback right back to
    // 0x0, so anything not usefully positive is treated as 1:1.
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    ScreenSize {
        width: preferred_logical.width * scale,
        height: preferred_logical.height * scale,
    }
}

/// Whether a tray click on a currently hidden panel should reopen it.
///
/// Clicking the tray icon while the panel is open is a request to *close*
/// it - but Windows moves the foreground window off the panel before the
/// click event is delivered, so the focus-loss dismiss timer has usually
/// already hidden the panel by the time the click is drained from the
/// event queue. Reopening at that point turns "click to close" into
/// "close, then immediately reopen". `now_since_dismiss` is how long ago
/// the *automatic* dismiss happened, or `None` when there wasn't one.
pub fn should_reopen_after_dismiss(
    now_since_dismiss: Option<Duration>,
    debounce: Duration,
) -> bool {
    match now_since_dismiss {
        Some(elapsed) => elapsed >= debounce,
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: ScreenSize = ScreenSize { width: 1920.0, height: 1080.0 };
    const PANEL: ScreenSize = ScreenSize { width: 360.0, height: 480.0 };

    #[test]
    fn centers_horizontally_on_the_tray_icon() {
        let tray_rect = ScreenRect { x: 900.0, y: 1052.0, width: 16.0, height: 16.0 };
        let position = compute_panel_position(tray_rect, PANEL, SCREEN);
        assert_eq!(position.x, 900.0 + 8.0 - 360.0 / 2.0);
    }

    #[test]
    fn sits_above_a_tray_icon_near_the_bottom_taskbar() {
        let tray_rect = ScreenRect { x: 900.0, y: 1052.0, width: 16.0, height: 16.0 };
        let position = compute_panel_position(tray_rect, PANEL, SCREEN);
        assert_eq!(position.y, 1052.0 - 480.0 - 8.0);
    }

    #[test]
    fn clamps_the_left_edge_when_the_tray_icon_is_near_the_screen_left_edge() {
        let tray_rect = ScreenRect { x: 2.0, y: 1052.0, width: 16.0, height: 16.0 };
        let position = compute_panel_position(tray_rect, PANEL, SCREEN);
        assert_eq!(position.x, 8.0);
    }

    #[test]
    fn clamps_the_right_edge_when_the_tray_icon_is_near_the_screen_right_edge() {
        // Real Windows tray icons sit here - a couple pixels from the
        // screen's right edge.
        let tray_rect = ScreenRect { x: 1900.0, y: 1052.0, width: 16.0, height: 16.0 };
        let position = compute_panel_position(tray_rect, PANEL, SCREEN);
        assert_eq!(position.x, SCREEN.width - PANEL.width - 8.0);
    }

    #[test]
    fn clamps_the_top_edge_when_there_is_no_room_above_the_tray_icon() {
        let tray_rect = ScreenRect { x: 900.0, y: 20.0, width: 16.0, height: 16.0 };
        let position = compute_panel_position(tray_rect, PANEL, SCREEN);
        assert_eq!(position.y, 8.0);
    }

    const ZERO: ScreenSize = ScreenSize { width: 0.0, height: 0.0 };

    #[test]
    fn keeps_the_measured_size_once_the_window_has_been_shown() {
        let measured = ScreenSize { width: 540.0, height: 720.0 };
        assert_eq!(resolve_panel_size(measured, PANEL, 1.5), measured);
    }

    #[test]
    fn falls_back_to_the_preferred_size_when_the_window_has_never_been_shown() {
        assert_eq!(resolve_panel_size(ZERO, PANEL, 1.0), PANEL);
    }

    #[test]
    fn scales_the_fallback_size_to_physical_pixels() {
        // 150% display scaling: 360x480 logical is 540x720 physical.
        assert_eq!(
            resolve_panel_size(ZERO, PANEL, 1.5),
            ScreenSize { width: 540.0, height: 720.0 }
        );
    }

    #[test]
    fn falls_back_when_only_one_measured_dimension_is_zero() {
        let half_measured = ScreenSize { width: 360.0, height: 0.0 };
        assert_eq!(resolve_panel_size(half_measured, PANEL, 1.0), PANEL);
    }

    #[test]
    fn treats_an_unusable_scale_factor_as_one_to_one() {
        // A window that has never been shown can report a scale factor of
        // 0; multiplying by it would collapse the fallback back to 0x0.
        assert_eq!(resolve_panel_size(ZERO, PANEL, 0.0), PANEL);
        assert_eq!(resolve_panel_size(ZERO, PANEL, f64::NAN), PANEL);
    }

    #[test]
    fn reopens_when_there_was_no_recent_auto_dismiss() {
        assert!(should_reopen_after_dismiss(None, DISMISS_DEBOUNCE));
    }

    #[test]
    fn does_not_reopen_just_inside_the_debounce_window() {
        let elapsed = DISMISS_DEBOUNCE - Duration::from_millis(1);
        assert!(!should_reopen_after_dismiss(Some(elapsed), DISMISS_DEBOUNCE));
    }

    #[test]
    fn does_not_reopen_when_the_dismiss_just_happened() {
        assert!(!should_reopen_after_dismiss(
            Some(Duration::ZERO),
            DISMISS_DEBOUNCE
        ));
    }

    #[test]
    fn reopens_at_the_exact_debounce_boundary() {
        assert!(should_reopen_after_dismiss(
            Some(DISMISS_DEBOUNCE),
            DISMISS_DEBOUNCE
        ));
    }

    #[test]
    fn reopens_just_outside_the_debounce_window() {
        let elapsed = DISMISS_DEBOUNCE + Duration::from_millis(1);
        assert!(should_reopen_after_dismiss(Some(elapsed), DISMISS_DEBOUNCE));
    }
}
