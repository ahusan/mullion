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

/// Where a popup opened at `point` (the mouse) goes: its top-left at the
/// point, flipped to the left or above where it would run past `work` (the
/// monitor's area minus the taskbar), then clamped inside it.
pub fn place_at_point(point: ScreenPoint, size: ScreenSize, work: ScreenRect) -> ScreenPoint {
    let right = work.x + work.width;
    let bottom = work.y + work.height;
    let x = if point.x + size.width > right { point.x - size.width } else { point.x };
    let y = if point.y + size.height > bottom { point.y - size.height } else { point.y };
    ScreenPoint {
        x: clamp(x, work.x, right - size.width),
        y: clamp(y, work.y, bottom - size.height),
    }
}

/// Like `f64::clamp`, but returns `max` instead of panicking when `min >
/// max` (happens when the panel is wider than the screen minus margins) -
/// pinning to the smaller of the two bounds is the least-bad fallback.
fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}

/// The panel's physical size, to both force via `Window::set_size` and feed
/// into `compute_panel_position`.
///
/// This is always derived from `preferred_logical` (the size the .slint
/// file declares) rather than read back from `slint::Window::size()` -
/// `size()` reflects whatever the OS actually created the window at, which
/// on Windows can be a size restored from that window's own placement
/// memory (keyed by exe path/window identity) rather than the app's
/// current request, observed directly: changing the .slint file's
/// preferred size and relaunching had no visible effect once the window
/// had been created once before. Explicitly setting the size on every show
/// makes it solely this app's decision, not the OS's.
pub fn resolve_panel_size(preferred_logical: ScreenSize, scale_factor: f64) -> ScreenSize {
    // A window that has never been shown can report a scale factor of 0;
    // multiplying by it would collapse the size to 0x0.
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
    fn a_popup_opens_at_the_point_and_flips_away_from_edges() {
        let work = ScreenRect { x: 0.0, y: 0.0, width: 1920.0, height: 1040.0 };
        let size = ScreenSize { width: 380.0, height: 420.0 };
        let at = |x, y| place_at_point(ScreenPoint { x, y }, size, work);
        assert_eq!(at(100.0, 100.0), ScreenPoint { x: 100.0, y: 100.0 });
        // Near the bottom-right corner it opens up and to the left.
        assert_eq!(at(1900.0, 1000.0), ScreenPoint { x: 1520.0, y: 580.0 });
        // On a second monitor to the left (negative x) it stays on that one.
        let left = ScreenRect { x: -1920.0, ..work };
        assert_eq!(place_at_point(ScreenPoint { x: -10.0, y: 10.0 }, size, left).x, -390.0);
    }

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

    #[test]
    fn uses_the_preferred_size_unscaled_at_100_percent() {
        assert_eq!(resolve_panel_size(PANEL, 1.0), PANEL);
    }

    #[test]
    fn scales_the_preferred_size_to_physical_pixels() {
        // 150% display scaling: 360x480 logical is 540x720 physical.
        assert_eq!(
            resolve_panel_size(PANEL, 1.5),
            ScreenSize { width: 540.0, height: 720.0 }
        );
    }

    #[test]
    fn treats_an_unusable_scale_factor_as_one_to_one() {
        // A window that has never been shown can report a scale factor of
        // 0; multiplying by it would collapse the size to 0x0.
        assert_eq!(resolve_panel_size(PANEL, 0.0), PANEL);
        assert_eq!(resolve_panel_size(PANEL, f64::NAN), PANEL);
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
