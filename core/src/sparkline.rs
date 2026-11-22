/// Builds an SVG path-commands string for a Slint `Path` element from a
/// series of values, plotted oldest-first left-to-right and normalized
/// against the `[min_value, max_value]` range into a `viewbox_width` x
/// `viewbox_height` coordinate space with (0, 0) at the top-left (higher
/// value -> smaller y, i.e. higher on screen). Slint's compiler rejects
/// `for`-loops as children of `Path` (no dynamic MoveTo/LineTo
/// generation), so the path has to be built as a single command string
/// here instead of in the .slint file.
///
/// Returns an empty string for fewer than 2 values - a single point
/// can't draw a line, and an empty `commands` renders nothing.
pub fn sparkline_path(
    values: &[f32],
    min_value: f32,
    max_value: f32,
    viewbox_width: f32,
    viewbox_height: f32,
) -> String {
    if values.len() < 2 {
        return String::new();
    }
    // A degenerate (non-positive) range would divide by zero; floor it so
    // a flat series still draws a flat line rather than NaN coordinates.
    let range = max_value - min_value;
    let range = if range > 0.0 { range } else { 1.0 };
    let step = viewbox_width / (values.len() - 1) as f32;

    let mut commands = String::new();
    for (i, &value) in values.iter().enumerate() {
        let x = i as f32 * step;
        // `f32::clamp` propagates NaN rather than clamping it, so a
        // non-finite value would format as the literal text "NaN" and
        // break the whole path string's SVG parse - plot it at the floor.
        let value = if value.is_finite() { value } else { min_value };
        let fraction = ((value - min_value) / range).clamp(0.0, 1.0);
        let y = viewbox_height - fraction * viewbox_height;
        let command = if i == 0 { "M" } else { "L" };
        commands.push_str(&format!("{command} {x:.2} {y:.2} "));
    }
    commands
}

/// Closes a `sparkline_path` line down to the bottom of its viewbox, for
/// the soft fill under the line. Empty in, empty out.
pub fn area_path(line: &str, viewbox_width: f32, viewbox_height: f32) -> String {
    let line = line.trim_end();
    if line.is_empty() {
        return String::new();
    }
    format!("{line} L {viewbox_width} {viewbox_height} L 0 {viewbox_height} Z")
}

/// The larger peak across two related series (e.g. network down/up, or
/// disk read/write) sharing one sparkline scale, floored at 1.0 so a
/// flat-zero pair still gets a usable (non-zero) `max_value`. Pair with
/// `min_value: 0.0` in `sparkline_path` - these are throughput-style
/// series where "0" is a meaningful floor.
pub fn shared_max(a: &[f32], b: &[f32]) -> f32 {
    a.iter().chain(b.iter()).copied().fold(1.0f32, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_path_closes_to_the_baseline() {
        // sparkline_path output ends in a space; area_path must not double it
        assert_eq!(
            area_path("M 0.00 10.00 L 100.00 20.00 ", 100.0, 30.0),
            "M 0.00 10.00 L 100.00 20.00 L 100 30 L 0 30 Z"
        );
        assert_eq!(area_path("", 100.0, 30.0), "");
    }

    #[test]
    fn returns_empty_string_for_fewer_than_two_values() {
        assert_eq!(sparkline_path(&[], 0.0, 100.0, 100.0, 24.0), "");
        assert_eq!(sparkline_path(&[50.0], 0.0, 100.0, 100.0, 24.0), "");
    }

    #[test]
    fn plots_two_points_at_the_expected_coordinates() {
        // 0% and 100% of a 0-100 range, over a 100x24 viewbox: the first
        // point sits at the bottom-left (y = viewbox_height), the second
        // at the top-right (y = 0).
        let path = sparkline_path(&[0.0, 100.0], 0.0, 100.0, 100.0, 24.0);
        assert_eq!(path, "M 0.00 24.00 L 100.00 0.00 ");
    }

    #[test]
    fn clamps_a_value_above_max_to_the_top_of_the_viewbox() {
        let path = sparkline_path(&[0.0, 200.0], 0.0, 100.0, 100.0, 24.0);
        assert_eq!(path, "M 0.00 24.00 L 100.00 0.00 ");
    }

    #[test]
    fn treats_a_non_positive_range_as_one() {
        // max_value <= min_value would otherwise divide by zero; flooring
        // the range to 1.0 keeps the fraction/clamp math well-defined.
        let path = sparkline_path(&[0.5, 1.0], 0.0, 0.0, 100.0, 24.0);
        assert_eq!(path, "M 0.00 12.00 L 100.00 0.00 ");
    }

    #[test]
    fn plots_a_non_finite_value_at_the_floor_instead_of_emitting_nan() {
        // f32::clamp propagates NaN rather than clamping it, so without a
        // guard the second point would format as the literal text "NaN"
        // and the whole path string would fail to parse as SVG.
        let path = sparkline_path(&[0.0, f32::NAN], 0.0, 100.0, 100.0, 24.0);
        assert_eq!(path, "M 0.00 24.00 L 100.00 24.00 ");
    }

    #[test]
    fn plots_against_a_nonzero_floor() {
        // A 20-40 range: 20 sits at the bottom, 30 exactly at mid-height,
        // 40 at the top.
        let path = sparkline_path(&[20.0, 30.0, 40.0], 20.0, 40.0, 100.0, 24.0);
        assert_eq!(path, "M 0.00 24.00 L 50.00 12.00 L 100.00 0.00 ");
    }

    #[test]
    fn shared_max_picks_the_larger_peak_across_both_series() {
        assert_eq!(shared_max(&[1.0, 5.0], &[2.0, 3.0]), 5.0);
        assert_eq!(shared_max(&[2.0, 3.0], &[1.0, 5.0]), 5.0);
    }

    #[test]
    fn shared_max_floors_at_one_when_both_series_are_zero() {
        assert_eq!(shared_max(&[0.0, 0.0], &[0.0, 0.0]), 1.0);
    }
}
