/// Builds an SVG path-commands string for a Slint `Path` element from a
/// series of values, plotted oldest-first left-to-right and normalized
/// against `max_value` into a `viewbox_width` x `viewbox_height`
/// coordinate space with (0, 0) at the top-left (higher value -> smaller
/// y, i.e. higher on screen). Slint's compiler rejects `for`-loops as
/// children of `Path` (no dynamic MoveTo/LineTo generation), so the path
/// has to be built as a single command string here instead of in the
/// .slint file.
///
/// Returns an empty string for fewer than 2 values - a single point
/// can't draw a line, and an empty `commands` renders nothing.
pub fn sparkline_path(
    values: &[f32],
    max_value: f32,
    viewbox_width: f32,
    viewbox_height: f32,
) -> String {
    if values.len() < 2 {
        return String::new();
    }
    // A max_value of 0 (e.g. no network/disk activity yet) would divide
    // by zero; floor it so a flat-zero history still draws a flat line
    // at the bottom rather than NaN coordinates.
    let max_value = if max_value > 0.0 { max_value } else { 1.0 };
    let step = viewbox_width / (values.len() - 1) as f32;

    let mut commands = String::new();
    for (i, &value) in values.iter().enumerate() {
        let x = i as f32 * step;
        // `f32::clamp` propagates NaN rather than clamping it, so a
        // non-finite value would format as the literal text "NaN" and
        // break the whole path string's SVG parse - plot it at zero.
        let value = if value.is_finite() { value } else { 0.0 };
        let fraction = (value / max_value).clamp(0.0, 1.0);
        let y = viewbox_height - fraction * viewbox_height;
        let command = if i == 0 { "M" } else { "L" };
        commands.push_str(&format!("{command} {x:.2} {y:.2} "));
    }
    commands
}

/// The larger peak across two related series (e.g. network down/up, or
/// disk read/write) sharing one sparkline scale, floored at 1.0 so a
/// flat-zero pair still gets a usable (non-zero) `max_value`.
pub fn shared_max(a: &[f32], b: &[f32]) -> f32 {
    a.iter().chain(b.iter()).copied().fold(1.0f32, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_empty_string_for_fewer_than_two_values() {
        assert_eq!(sparkline_path(&[], 100.0, 100.0, 24.0), "");
        assert_eq!(sparkline_path(&[50.0], 100.0, 100.0, 24.0), "");
    }

    #[test]
    fn plots_two_points_at_the_expected_coordinates() {
        // 0% and 100% of a 100-max range, over a 100x24 viewbox: the
        // first point sits at the bottom-left (y = viewbox_height), the
        // second at the top-right (y = 0).
        let path = sparkline_path(&[0.0, 100.0], 100.0, 100.0, 24.0);
        assert_eq!(path, "M 0.00 24.00 L 100.00 0.00 ");
    }

    #[test]
    fn clamps_a_value_above_max_to_the_top_of_the_viewbox() {
        let path = sparkline_path(&[0.0, 200.0], 100.0, 100.0, 24.0);
        assert_eq!(path, "M 0.00 24.00 L 100.00 0.00 ");
    }

    #[test]
    fn treats_a_non_positive_max_value_as_one() {
        // max_value <= 0 would otherwise divide by zero; flooring it to
        // 1.0 keeps the fraction/clamp math well-defined.
        let path = sparkline_path(&[0.5, 1.0], 0.0, 100.0, 24.0);
        assert_eq!(path, "M 0.00 12.00 L 100.00 0.00 ");
    }

    #[test]
    fn plots_a_non_finite_value_at_the_bottom_instead_of_emitting_nan() {
        // f32::clamp propagates NaN rather than clamping it, so without a
        // guard the second point would format as the literal text "NaN"
        // and the whole path string would fail to parse as SVG.
        let path = sparkline_path(&[0.0, f32::NAN], 100.0, 100.0, 24.0);
        assert_eq!(path, "M 0.00 24.00 L 100.00 24.00 ");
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
