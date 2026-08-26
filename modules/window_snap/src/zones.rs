// Only constructed/consumed from win32.rs, which is cfg(windows)-gated -
// genuinely unused elsewhere outside this module's own tests.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapZone {
    Left,
    Right,
    Top,
    Bottom,
}

impl SnapZone {
    /// Computes this zone's target rect within `work_area`. The second half
    /// of each split is sized as `total - first_half` rather than `total /
    /// 2` again, so Left+Right (or Top+Bottom) always tile the work area
    /// exactly - no 1px gap or overlap on an odd-sized monitor.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn target_rect(self, work_area: Rect) -> Rect {
        match self {
            SnapZone::Left => Rect {
                x: work_area.x,
                y: work_area.y,
                width: work_area.width / 2,
                height: work_area.height,
            },
            SnapZone::Right => {
                let half = work_area.width / 2;
                Rect {
                    x: work_area.x + half,
                    y: work_area.y,
                    width: work_area.width - half,
                    height: work_area.height,
                }
            }
            SnapZone::Top => Rect {
                x: work_area.x,
                y: work_area.y,
                width: work_area.width,
                height: work_area.height / 2,
            },
            SnapZone::Bottom => {
                let half = work_area.height / 2;
                Rect {
                    x: work_area.x,
                    y: work_area.y + half,
                    width: work_area.width,
                    height: work_area.height - half,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK_AREA: Rect = Rect {
        x: 10,
        y: 20,
        width: 1921,
        height: 1081,
    };

    #[test]
    fn left_and_right_tile_exactly() {
        let left = SnapZone::Left.target_rect(WORK_AREA);
        let right = SnapZone::Right.target_rect(WORK_AREA);
        assert_eq!(left.x, WORK_AREA.x);
        assert_eq!(left.x + left.width, right.x);
        assert_eq!(right.x + right.width, WORK_AREA.x + WORK_AREA.width);
        assert_eq!(left.height, WORK_AREA.height);
        assert_eq!(right.height, WORK_AREA.height);
    }

    #[test]
    fn top_and_bottom_tile_exactly() {
        let top = SnapZone::Top.target_rect(WORK_AREA);
        let bottom = SnapZone::Bottom.target_rect(WORK_AREA);
        assert_eq!(top.y, WORK_AREA.y);
        assert_eq!(top.y + top.height, bottom.y);
        assert_eq!(bottom.y + bottom.height, WORK_AREA.y + WORK_AREA.height);
        assert_eq!(top.width, WORK_AREA.width);
        assert_eq!(bottom.width, WORK_AREA.width);
    }

    #[test]
    fn even_work_area_splits_evenly() {
        let work_area = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let left = SnapZone::Left.target_rect(work_area);
        let right = SnapZone::Right.target_rect(work_area);
        assert_eq!(left.width, 960);
        assert_eq!(right.width, 960);
    }
}
