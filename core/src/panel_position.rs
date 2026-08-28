const SCREEN_MARGIN: f64 = 8.0;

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
}
