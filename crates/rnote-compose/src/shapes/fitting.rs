//! Fitting a hand-drawn stroke to a clean geometric shape.
//!
//! The fitting is used when the user holds the pen still at the end of a
//! freehand stroke: the rough stroke is then replaced by the shape that
//! matches it best.

use super::{Arrow, CubicBezier, Ellipse, Line, Polygon, Rectangle, Shape};
use p2d::glamx::DAffine2;
use p2d::math::Vector2;
use p2d::shape::Cuboid;

/// The minimum length of a stroke that is considered for fitting.
const MIN_PATH_LENGTH: f64 = 24.0;
/// The minimum diagonal of the bounding box of a stroke.
const MIN_DIAGONAL: f64 = 12.0;
/// The maximum distance between the stroke ends for it to count as closed.
const CLOSED_GAP_RATIO: f64 = 0.18;
/// The absolute minimum distance between the stroke ends for a closed stroke.
const CLOSED_GAP_MIN: f64 = 6.0;
/// The maximum error (relative to the shape size) for a shape to be accepted.
const MAX_ERROR: f64 = 0.11;

/// Fits a clean shape to the given stroke points.
///
/// Returns `None` when the stroke does not resemble a supported shape closely
/// enough. The points are expected in document coordinates, in stroke order.
pub fn fit_shape(points: &[Vector2]) -> Option<Shape> {
    let points = dedup_points(points, 0.5);
    if points.len() < 4 {
        return None;
    }

    let path_length = polyline_length(&points);
    let diag = bounding_diagonal(&points);
    if path_length < MIN_PATH_LENGTH || diag < MIN_DIAGONAL {
        return None;
    }

    let spacing = (diag / 96.0).clamp(1.5, 8.0);
    let resampled = resample_polyline(&points, spacing);
    let fit_points = if resampled.len() >= 4 {
        &resampled[..]
    } else {
        &points[..]
    };

    let closed = is_closed(fit_points, path_length, diag);

    // (error, bias, shape). A small bias keeps simple primitives preferred
    // over polygons when both fit equally well.
    let mut best: Option<(f64, Shape)> = None;
    let mut consider = |error: f64, bias: f64, shape: Shape| {
        if !error.is_finite() {
            return;
        }
        let score = error + bias;
        if best
            .as_ref()
            .is_none_or(|(best_score, _)| score < *best_score)
        {
            best = Some((score, shape));
        }
    };

    if closed {
        if let Some((shape, error)) = fit_rectangle(fit_points, diag) {
            consider(error, 0.0, shape);
        }
        if let Some((shape, error)) = fit_ellipse(fit_points, diag) {
            consider(error, 0.002, shape);
        }
        if let Some((shape, error)) = fit_polygon(fit_points, diag) {
            consider(error, 0.006, shape);
        }
    } else {
        if let Some((shape, error)) = fit_line(fit_points) {
            consider(error, 0.0, shape);
        }
        if let Some((shape, error)) = fit_arrow(fit_points) {
            consider(error, 0.001, shape);
        }
        if let Some((shape, error)) = fit_arc(fit_points) {
            consider(error, 0.004, shape);
        }
    }

    best.filter(|(score, _)| *score < MAX_ERROR)
        .map(|(_, shape)| shape)
}

fn dedup_points(points: &[Vector2], min_distance: f64) -> Vec<Vector2> {
    let mut result: Vec<Vector2> = Vec::with_capacity(points.len());
    for point in points {
        if result
            .last()
            .is_none_or(|last| (*point - *last).length() >= min_distance)
        {
            result.push(*point);
        }
    }
    result
}

/// Resamples a polyline to approximately uniform arc-length spacing so slow
/// pen movement does not skew centroids, covariances, or RMS errors.
fn resample_polyline(points: &[Vector2], spacing: f64) -> Vec<Vector2> {
    if points.len() < 2 || spacing <= 0.0 {
        return points.to_vec();
    }

    let mut result = Vec::with_capacity(points.len());
    result.push(points[0]);
    let mut accumulated = 0.0;
    let mut prev = points[0];

    for &curr in &points[1..] {
        let mut seg = curr - prev;
        let mut seg_len = seg.length();
        while accumulated + seg_len >= spacing && seg_len > 1e-9 {
            let t = (spacing - accumulated) / seg_len;
            let next_pt = prev + seg * t;
            result.push(next_pt);
            prev = next_pt;
            seg = curr - prev;
            seg_len = seg.length();
            accumulated = 0.0;
        }
        accumulated += seg_len;
        prev = curr;
    }

    if let Some(&last) = points.last()
        && result.last().is_none_or(|p| (last - *p).length() > 1e-6)
    {
        result.push(last);
    }

    result
}

fn polyline_length(points: &[Vector2]) -> f64 {
    points
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).length())
        .sum()
}

fn bounding_diagonal(points: &[Vector2]) -> f64 {
    let mut mins = Vector2::splat(f64::INFINITY);
    let mut maxs = Vector2::splat(f64::NEG_INFINITY);
    for point in points {
        mins = mins.min(*point);
        maxs = maxs.max(*point);
    }
    (maxs - mins).length()
}

fn is_closed(points: &[Vector2], path_length: f64, diag: f64) -> bool {
    let max_gap = (CLOSED_GAP_RATIO * path_length)
        .max(CLOSED_GAP_MIN)
        .min(0.35 * diag);
    let first = points[0];
    let last = points[points.len() - 1];
    if (last - first).length() <= max_gap {
        return true;
    }

    // Handle slight overshoot past the start point at the end of a closed stroke.
    let head_end = (points.len() / 6).max(1);
    points[..head_end]
        .iter()
        .any(|p| (last - *p).length() <= max_gap)
}

fn mean_point(points: &[Vector2]) -> Vector2 {
    points.iter().copied().sum::<Vector2>() / points.len() as f64
}

/// Solves a 3x3 linear system with Gaussian elimination.
fn solve3(mut matrix: [[f64; 3]; 3], mut rhs: [f64; 3]) -> Option<[f64; 3]> {
    for column in 0..3 {
        let mut pivot = column;
        for row in (column + 1)..3 {
            if matrix[row][column].abs() > matrix[pivot][column].abs() {
                pivot = row;
            }
        }
        if matrix[pivot][column].abs() < 1e-12 {
            return None;
        }
        matrix.swap(column, pivot);
        rhs.swap(column, pivot);

        for row in (column + 1)..3 {
            let factor = matrix[row][column] / matrix[column][column];
            for k in column..3 {
                matrix[row][k] -= factor * matrix[column][k];
            }
            rhs[row] -= factor * rhs[column];
        }
    }

    let mut solution = [0.0; 3];
    for row in (0..3).rev() {
        let mut value = rhs[row];
        for k in (row + 1)..3 {
            value -= matrix[row][k] * solution[k];
        }
        solution[row] = value / matrix[row][row];
    }
    Some(solution)
}

/// Distance from a point to a line segment.
fn distance_to_segment(point: Vector2, start: Vector2, end: Vector2) -> f64 {
    let segment = end - start;
    let segment_length_sq = segment.length_squared();
    if segment_length_sq < 1e-12 {
        return (point - start).length();
    }
    let t = ((point - start).dot(segment) / segment_length_sq).clamp(0.0, 1.0);
    (point - (start + segment * t)).length()
}

/// Kasa circle fit: algebraic least squares fit of `x^2 + y^2 = 2ax + 2by + c`,
/// centered around the point cloud mean for numerical stability.
fn fit_circle(points: &[Vector2]) -> Option<(Vector2, f64)> {
    let n = points.len() as f64;
    let origin = mean_point(points);
    let mut sx = 0.0;
    let mut sy = 0.0;
    let mut sxx = 0.0;
    let mut syy = 0.0;
    let mut sxy = 0.0;
    let mut sxz = 0.0;
    let mut syz = 0.0;
    let mut sz = 0.0;

    for point in points {
        let x = point.x - origin.x;
        let y = point.y - origin.y;
        let z = x * x + y * y;
        sx += x;
        sy += y;
        sxx += x * x;
        syy += y * y;
        sxy += x * y;
        sxz += x * z;
        syz += y * z;
        sz += z;
    }

    let solution = solve3(
        [[sxx, sxy, sx], [sxy, syy, sy], [sx, sy, n]],
        [sxz, syz, sz],
    )?;
    let a = solution[0] * 0.5;
    let b = solution[1] * 0.5;
    let c = solution[2];
    let radius_sq = c + a * a + b * b;
    if !radius_sq.is_finite() || radius_sq <= 0.0 {
        return None;
    }
    Some((origin + Vector2::new(a, b), radius_sq.sqrt()))
}

/// Snaps an angle within `tolerance` radians of a multiple of PI/2 to that exact cardinal angle.
pub fn snap_cardinal_angle(angle: f64, tolerance: f64) -> f64 {
    let quarter = std::f64::consts::FRAC_PI_2;
    let nearest = (angle / quarter).round() * quarter;
    if (angle - nearest).abs() <= tolerance {
        nearest
    } else {
        angle
    }
}

/// Snaps an angle within `tolerance` radians of a multiple of PI/4 (0°, 45°, 90°, ...)
/// to that exact angle.
pub fn snap_octant_angle(angle: f64, tolerance: f64) -> f64 {
    let octant = std::f64::consts::FRAC_PI_4;
    let nearest = (angle / octant).round() * octant;
    if (angle - nearest).abs() <= tolerance {
        nearest
    } else {
        angle
    }
}

/// Snaps an angle to multiples of 15° (PI/12), with stronger preference for 45° multiples.
pub fn snap_angle_15deg(angle: f64) -> f64 {
    let octant = snap_octant_angle(angle, 0.08);
    if (octant - angle).abs() > 1e-9 {
        return octant;
    }
    let step = std::f64::consts::PI / 12.0;
    let nearest = (angle / step).round() * step;
    if (angle - nearest).abs() <= 0.045 {
        nearest
    } else {
        angle
    }
}

fn fit_arrow(points: &[Vector2]) -> Option<(Shape, f64)> {
    if points.len() < 8 {
        return None;
    }
    let total_len = polyline_length(points);
    if total_len < MIN_PATH_LENGTH * 1.4 {
        return None;
    }

    // Find the first sharp reversal in the second half of the stroke (the arrow tip).
    let start_idx = points.len() / 2;
    let mut best: Option<(Shape, f64)> = None;
    for k in start_idx..(points.len() - 2) {
        let prev_dir = points[k] - points[k - 1];
        let next_dir = points[k + 1] - points[k];
        let p_len = prev_dir.length();
        let n_len = next_dir.length();
        if p_len < 1e-6 || n_len < 1e-6 {
            continue;
        }
        let cos_turn = prev_dir.dot(next_dir) / (p_len * n_len);
        // Sharp reversal (> ~110 degrees) marks transition from shaft to arrowhead.
        if cos_turn > -0.34 {
            continue;
        }

        let shaft = &points[..=k];
        let tail = &points[k..];
        let tail_len = polyline_length(tail);
        if tail_len < 8.0 || tail_len > 0.55 * total_len {
            continue;
        }
        let Some((Shape::Line(shaft_line), shaft_err)) = fit_line(shaft) else {
            continue;
        };
        let shaft_vec = shaft_line.end - shaft_line.start;
        let shaft_len = shaft_vec.length();
        if shaft_len < 28.0 {
            continue;
        }
        let shaft_dir = shaft_vec / shaft_len;
        let tip = shaft_line.end;

        let mut max_wing_dist = 0.0_f64;
        let mut has_back_wing = false;
        for &pt in &tail[1..] {
            let rel = pt - tip;
            let dist = rel.length();
            max_wing_dist = max_wing_dist.max(dist);
            if dist > 6.0 && rel.dot(shaft_dir) < -0.15 * dist {
                has_back_wing = true;
            }
        }
        if !has_back_wing || max_wing_dist > 0.45 * shaft_len {
            continue;
        }

        let score = shaft_err;
        if best.as_ref().is_none_or(|(_, b_err)| score < *b_err) {
            best = Some((
                Shape::Arrow(Arrow {
                    start: shaft_line.start,
                    tip,
                }),
                score,
            ));
        }
    }
    best
}

fn fit_line(points: &[Vector2]) -> Option<(Shape, f64)> {
    let n = points.len() as f64;
    let center = mean_point(points);

    let mut cxx = 0.0;
    let mut cyy = 0.0;
    let mut cxy = 0.0;
    for point in points {
        let delta = *point - center;
        cxx += delta.x * delta.x;
        cyy += delta.y * delta.y;
        cxy += delta.x * delta.y;
    }

    let raw_angle = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
    let angle = snap_octant_angle(raw_angle, 0.06);
    let mut direction = Vector2::new(angle.cos(), angle.sin());
    if direction.dot(points[points.len() - 1] - points[0]) < 0.0 {
        direction = -direction;
    }
    let normal = Vector2::new(-direction.y, direction.x);

    let mut min_t = f64::INFINITY;
    let mut max_t = f64::NEG_INFINITY;
    let mut squared_error = 0.0;
    let mut max_deviation: f64 = 0.0;
    for point in points {
        let delta = *point - center;
        let t = delta.dot(direction);
        min_t = min_t.min(t);
        max_t = max_t.max(t);
        let deviation = delta.dot(normal).abs();
        squared_error += deviation * deviation;
        max_deviation = max_deviation.max(deviation);
    }

    let length = max_t - min_t;
    if length < MIN_PATH_LENGTH {
        return None;
    }
    let error = (squared_error / n).sqrt() / length;
    if error > 0.035 || max_deviation > 0.06 * length {
        return None;
    }

    Some((
        Shape::Line(Line {
            start: center + direction * min_t,
            end: center + direction * max_t,
        }),
        error,
    ))
}

fn fit_arc(points: &[Vector2]) -> Option<(Shape, f64)> {
    let (center, radius) = fit_circle(points)?;
    if radius < 8.0 {
        return None;
    }

    let mut squared_error = 0.0;
    for point in points {
        let radial = ((*point - center).length() - radius) / radius;
        squared_error += radial * radial;
    }
    let error = (squared_error / points.len() as f64).sqrt();
    if error > 0.09 {
        return None;
    }

    // Unwrap the angles so that the sweep follows the drawn direction.
    let mut previous = (points[0] - center).y.atan2((points[0] - center).x);
    let start_angle = previous;
    let mut sweep = 0.0;
    for point in &points[1..] {
        let mut angle = (point.y - center.y).atan2(point.x - center.x);
        while angle - previous > std::f64::consts::PI {
            angle -= 2.0 * std::f64::consts::PI;
        }
        while angle - previous < -std::f64::consts::PI {
            angle += 2.0 * std::f64::consts::PI;
        }
        sweep += angle - previous;
        previous = angle;
    }

    if sweep.abs() < 0.35 || sweep.abs() > std::f64::consts::PI {
        return None;
    }

    let end_angle = start_angle + sweep;
    let start = center + Vector2::new(start_angle.cos(), start_angle.sin()) * radius;
    let end = center + Vector2::new(end_angle.cos(), end_angle.sin()) * radius;
    let chord = (end - start).length();
    if chord < MIN_PATH_LENGTH * 0.5 {
        return None;
    }

    let chord_direction = (end - start) / chord;
    let chord_normal = Vector2::new(-chord_direction.y, chord_direction.x);
    let max_sagitta = points
        .iter()
        .map(|point| (*point - start).dot(chord_normal).abs())
        .fold(0.0, f64::max);
    if max_sagitta < 0.02 * chord {
        return None;
    }

    let k = 4.0 / 3.0 * (sweep / 4.0).tan();
    let start_tangent = Vector2::new(-start_angle.sin(), start_angle.cos());
    let end_tangent = Vector2::new(-end_angle.sin(), end_angle.cos());
    let cp1 = start + start_tangent * (k * radius);
    let cp2 = end - end_tangent * (k * radius);

    Some((
        Shape::CubicBezier(CubicBezier {
            start,
            cp1,
            cp2,
            end,
        }),
        error,
    ))
}

fn fit_ellipse(points: &[Vector2], diag: f64) -> Option<(Shape, f64)> {
    let n = points.len() as f64;
    let center = mean_point(points);

    let mut cxx = 0.0;
    let mut cyy = 0.0;
    let mut cxy = 0.0;
    for point in points {
        let delta = *point - center;
        cxx += delta.x * delta.x;
        cyy += delta.y * delta.y;
        cxy += delta.x * delta.y;
    }
    cxx /= n;
    cyy /= n;
    cxy /= n;

    let trace = cxx + cyy;
    let determinant = cxx * cyy - cxy * cxy;
    let discriminant = (trace * trace / 4.0 - determinant).max(0.0).sqrt();
    let major_variance = trace / 2.0 + discriminant;
    let minor_variance = trace / 2.0 - discriminant;
    if major_variance <= 0.0 || minor_variance <= 0.0 {
        return None;
    }

    let major_radius = (2.0 * major_variance).sqrt();
    let minor_radius = (2.0 * minor_variance).sqrt();
    if major_radius < 6.0 || minor_radius < 6.0 {
        return None;
    }
    if major_radius / minor_radius > 4.0 {
        return None;
    }

    let angle = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
    let major_axis = Vector2::new(angle.cos(), angle.sin());
    let minor_axis = Vector2::new(-angle.sin(), angle.cos());

    let mut squared_radial_error = 0.0;
    let mut squared_diag_error = 0.0;
    for point in points {
        let delta = *point - center;
        let x = delta.dot(major_axis) / major_radius;
        let y = delta.dot(minor_axis) / minor_radius;
        let norm = (x * x + y * y).sqrt();
        let radial = norm - 1.0;
        squared_radial_error += radial * radial;
        // Approximate Euclidean distance to the ellipse divided by `diag` so
        // scores are directly comparable with `fit_rectangle` and `fit_polygon`.
        let approx_dist = if norm > 1e-9 {
            delta.length() * (1.0 - 1.0 / norm).abs()
        } else {
            minor_radius
        };
        let norm_diag = approx_dist / diag;
        squared_diag_error += norm_diag * norm_diag;
    }
    let radial_error = (squared_radial_error / n).sqrt();
    if radial_error > 0.13 {
        return None;
    }
    let error = (squared_diag_error / n).sqrt();

    // A nearly circular stroke becomes a circle instead of a rotated ellipse.
    let (radii, shape_angle) = if (0.88..=1.14).contains(&(major_radius / minor_radius)) {
        let radius = (major_radius + minor_radius) * 0.5;
        (Vector2::new(radius, radius), 0.0)
    } else {
        (Vector2::new(major_radius, minor_radius), angle)
    };
    Some((
        Shape::Ellipse(Ellipse {
            radii,
            affine: DAffine2::from_translation(center) * DAffine2::from_angle(shape_angle),
        }),
        error,
    ))
}

fn convex_hull(points: &[Vector2]) -> Vec<Vector2> {
    let mut sorted = points.to_vec();
    sorted.sort_by(|a, b| {
        a.x.partial_cmp(&b.x)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.y.partial_cmp(&b.y).unwrap_or(std::cmp::Ordering::Equal))
    });
    sorted.dedup_by(|a, b| (*a - *b).length() < 1e-9);

    if sorted.len() <= 2 {
        return sorted;
    }

    let cross = |o: Vector2, a: Vector2, b: Vector2| (a - o).perp_dot(b - o);

    let mut lower: Vec<Vector2> = Vec::new();
    for point in &sorted {
        while lower.len() >= 2
            && cross(lower[lower.len() - 2], lower[lower.len() - 1], *point) <= 0.0
        {
            lower.pop();
        }
        lower.push(*point);
    }

    let mut upper: Vec<Vector2> = Vec::new();
    for point in sorted.iter().rev() {
        while upper.len() >= 2
            && cross(upper[upper.len() - 2], upper[upper.len() - 1], *point) <= 0.0
        {
            upper.pop();
        }
        upper.push(*point);
    }

    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn fit_rectangle(points: &[Vector2], diag: f64) -> Option<(Shape, f64)> {
    let hull = convex_hull(points);
    if hull.len() < 3 {
        return None;
    }

    let mut best: Option<(f64, Vector2, Vector2, f64)> = None;
    for index in 0..hull.len() {
        let start = hull[index];
        let end = hull[(index + 1) % hull.len()];
        let edge = end - start;
        if edge.length() < 1e-6 {
            continue;
        }
        let angle = edge.y.atan2(edge.x);
        let axis = Vector2::new(angle.cos(), angle.sin());
        let normal = Vector2::new(-angle.sin(), angle.cos());

        let mut min_axis = f64::INFINITY;
        let mut max_axis = f64::NEG_INFINITY;
        let mut min_normal = f64::INFINITY;
        let mut max_normal = f64::NEG_INFINITY;
        for point in &hull {
            let axis_projection = point.dot(axis);
            let normal_projection = point.dot(normal);
            min_axis = min_axis.min(axis_projection);
            max_axis = max_axis.max(axis_projection);
            min_normal = min_normal.min(normal_projection);
            max_normal = max_normal.max(normal_projection);
        }

        let area = (max_axis - min_axis) * (max_normal - min_normal);
        if best.is_none_or(|(best_area, _, _, _)| area < best_area) {
            let center =
                axis * ((min_axis + max_axis) * 0.5) + normal * ((min_normal + max_normal) * 0.5);
            let half_extents =
                Vector2::new((max_axis - min_axis) * 0.5, (max_normal - min_normal) * 0.5);
            best = Some((area, center, half_extents, angle));
        }
    }

    let (_, center, half_extents, angle) = best?;
    if half_extents.x < 4.0 || half_extents.y < 4.0 {
        return None;
    }

    let rect_diagonal = 2.0 * half_extents.length();
    let axis = Vector2::new(angle.cos(), angle.sin());
    let normal = Vector2::new(-angle.sin(), angle.cos());
    let tolerance = 0.08 * rect_diagonal;

    let mut squared_error = 0.0;
    let mut edge_min = [f64::INFINITY; 4];
    let mut edge_max = [f64::NEG_INFINITY; 4];
    for point in points {
        let delta = *point - center;
        let x = delta.dot(axis);
        let y = delta.dot(normal);
        let abs_x = x.abs();
        let abs_y = y.abs();

        let dx = (abs_x - half_extents.x).max(0.0);
        let dy = (abs_y - half_extents.y).max(0.0);
        let distance = if dx > 0.0 || dy > 0.0 {
            (dx * dx + dy * dy).sqrt()
        } else {
            (half_extents.x - abs_x).min(half_extents.y - abs_y)
        };
        squared_error += distance * distance;

        if (x - half_extents.x).abs() < tolerance && abs_y <= half_extents.y * 1.05 {
            edge_min[0] = edge_min[0].min(y);
            edge_max[0] = edge_max[0].max(y);
        }
        if (x + half_extents.x).abs() < tolerance && abs_y <= half_extents.y * 1.05 {
            edge_min[1] = edge_min[1].min(y);
            edge_max[1] = edge_max[1].max(y);
        }
        if (y - half_extents.y).abs() < tolerance && abs_x <= half_extents.x * 1.05 {
            edge_min[2] = edge_min[2].min(x);
            edge_max[2] = edge_max[2].max(x);
        }
        if (y + half_extents.y).abs() < tolerance && abs_x <= half_extents.x * 1.05 {
            edge_min[3] = edge_min[3].min(x);
            edge_max[3] = edge_max[3].max(x);
        }
    }

    // All four sides must have substantial point coverage, otherwise this is e.g. a triangle.
    let side_lengths = [
        2.0 * half_extents.y,
        2.0 * half_extents.y,
        2.0 * half_extents.x,
        2.0 * half_extents.x,
    ];
    for i in 0..4 {
        let span = (edge_max[i] - edge_min[i]).max(0.0);
        if span < 0.25 * side_lengths[i] {
            return None;
        }
    }

    let error = (squared_error / points.len() as f64).sqrt() / diag;
    if error > 0.075 {
        return None;
    }

    let snapped_angle = snap_cardinal_angle(angle, 0.06);
    let final_extents = if (half_extents.x / half_extents.y - 1.0).abs() <= 0.12 {
        let side = (half_extents.x + half_extents.y) * 0.5;
        Vector2::new(side, side)
    } else {
        half_extents
    };
    Some((
        Shape::Rectangle(Rectangle {
            cuboid: Cuboid::new(final_extents),
            affine: DAffine2::from_translation(center) * DAffine2::from_angle(snapped_angle),
        }),
        error,
    ))
}

/// Ramer-Douglas-Peucker simplification of an open polyline.
fn simplify_rdp(points: &[Vector2], epsilon: f64) -> Vec<Vector2> {
    if points.len() < 3 {
        return points.to_vec();
    }

    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;

    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((start, end)) = stack.pop() {
        let mut max_distance = 0.0;
        let mut max_index = start;
        for index in (start + 1)..end {
            let distance = distance_to_segment(points[index], points[start], points[end]);
            if distance > max_distance {
                max_distance = distance;
                max_index = index;
            }
        }
        if max_distance > epsilon && max_index > start {
            keep[max_index] = true;
            stack.push((start, max_index));
            stack.push((max_index, end));
        }
    }

    points
        .iter()
        .zip(keep)
        .filter_map(|(point, keep)| keep.then_some(*point))
        .collect()
}

/// Simplifies a closed stroke, starting at a point far away from the centroid
/// so that a corner is not split in the middle.
fn simplify_closed(points: &[Vector2], epsilon: f64, diag: f64) -> Vec<Vector2> {
    if points.len() < 4 {
        return points.to_vec();
    }

    let center = mean_point(points);
    let start_index = points
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| {
            (**a - center)
                .length()
                .partial_cmp(&(**b - center).length())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(index, _)| index)
        .unwrap_or(0);

    let mut closed: Vec<Vector2> = Vec::with_capacity(points.len() + 1);
    for offset in 0..points.len() {
        closed.push(points[(start_index + offset) % points.len()]);
    }
    closed.push(closed[0]);

    let mut vertices = simplify_rdp(&closed, epsilon);
    if vertices.len() > 1 && (vertices[vertices.len() - 1] - vertices[0]).length() < 1e-6 {
        vertices.pop();
    }

    let min_edge = 0.02 * diag;
    let mut cleaned: Vec<Vector2> = Vec::with_capacity(vertices.len());
    for vertex in vertices {
        if cleaned
            .last()
            .is_none_or(|last| (vertex - *last).length() >= min_edge)
        {
            cleaned.push(vertex);
        }
    }
    if cleaned.len() > 1 && (cleaned[cleaned.len() - 1] - cleaned[0]).length() < min_edge {
        cleaned.pop();
    }
    remove_collinear(cleaned, diag)
}

/// Removes vertices that only split a straight edge (e.g. a corner that was
/// split into two nearly collinear points by the simplification).
fn remove_collinear(vertices: Vec<Vector2>, diag: f64) -> Vec<Vector2> {
    let mut vertices = vertices;
    let min_distance = 0.03 * diag;
    let mut changed = true;
    while changed && vertices.len() > 3 {
        changed = false;
        let n = vertices.len();
        for index in 0..n {
            let previous = vertices[(index + n - 1) % n];
            let current = vertices[index];
            let next = vertices[(index + 1) % n];
            let incoming = current - previous;
            let outgoing = next - current;
            if incoming.length() < 1e-9 || outgoing.length() < 1e-9 {
                vertices.remove(index);
                changed = true;
                break;
            }
            let cosine = incoming.dot(outgoing) / (incoming.length() * outgoing.length());
            let turn_angle = cosine.clamp(-1.0, 1.0).acos();
            let distance = distance_to_segment(current, previous, next);
            if turn_angle < 0.35 || distance < min_distance {
                vertices.remove(index);
                changed = true;
                break;
            }
        }
    }
    vertices
}

fn is_near_rectangle(vertices: &[Vector2]) -> bool {
    if vertices.len() != 4 {
        return false;
    }
    for index in 0..4 {
        let a = vertices[index];
        let b = vertices[(index + 1) % 4];
        let c = vertices[(index + 2) % 4];
        let incoming = b - a;
        let outgoing = c - b;
        if incoming.length() < 1e-9 || outgoing.length() < 1e-9 {
            return false;
        }
        let cosine = incoming.dot(outgoing) / (incoming.length() * outgoing.length());
        if cosine.abs() > 0.25 {
            return false;
        }
    }
    true
}

fn is_convex(vertices: &[Vector2]) -> bool {
    let n = vertices.len();
    if n < 3 {
        return false;
    }
    let mut sign = 0.0;
    let mut total_turn = 0.0;
    for index in 0..n {
        let a = vertices[index];
        let b = vertices[(index + 1) % n];
        let c = vertices[(index + 2) % n];
        let incoming = b - a;
        let outgoing = c - b;
        let len_prod = incoming.length() * outgoing.length();
        if len_prod < 1e-9 {
            return false;
        }
        let cross = incoming.perp_dot(outgoing);
        if cross.abs() >= 1e-6 {
            let current_sign = cross.signum();
            if sign == 0.0 {
                sign = current_sign;
            } else if current_sign != sign {
                return false;
            }
        }
        let cosine = (incoming.dot(outgoing) / len_prod).clamp(-1.0, 1.0);
        total_turn += cosine.acos();
    }
    // A simple convex polygon has total exterior turn angle == 2*PI.
    // Self-intersecting stars have winding >= 2 (total_turn >= 4*PI).
    sign != 0.0 && (total_turn - std::f64::consts::TAU).abs() < 0.5
}

fn fit_polygon(points: &[Vector2], diag: f64) -> Option<(Shape, f64)> {
    let vertices = simplify_closed(points, 0.07 * diag, diag);
    let n = vertices.len();
    if !(3..=8).contains(&n) || !is_convex(&vertices) {
        return None;
    }

    // Rectangles are already handled by `fit_rectangle` in `fit_shape`.
    if is_near_rectangle(&vertices) {
        return None;
    }

    let min_edge = 0.05 * diag;
    for index in 0..n {
        if (vertices[(index + 1) % n] - vertices[index]).length() < min_edge {
            return None;
        }
    }

    let mut squared_error = 0.0;
    for point in points {
        let mut min_distance = f64::INFINITY;
        for index in 0..n {
            min_distance = min_distance.min(distance_to_segment(
                *point,
                vertices[index],
                vertices[(index + 1) % n],
            ));
        }
        squared_error += min_distance * min_distance;
    }
    let error = (squared_error / points.len() as f64).sqrt() / diag;
    if error > 0.075 {
        return None;
    }

    Some((
        Shape::Polygon(Polygon {
            start: vertices[0],
            path: vertices[1..].to_vec(),
        }),
        error,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noisy(points: impl IntoIterator<Item = Vector2>, amplitude: f64) -> Vec<Vector2> {
        points
            .into_iter()
            .enumerate()
            .map(|(index, point)| {
                let phase = index as f64 * 1.7;
                point + Vector2::new(phase.sin(), (phase * 1.3).cos()) * amplitude
            })
            .collect()
    }

    fn line_points() -> Vec<Vector2> {
        noisy(
            (0..=40).map(|index| {
                let t = index as f64 / 40.0;
                Vector2::new(t * 220.0, t * 60.0)
            }),
            1.5,
        )
    }

    fn circle_points() -> Vec<Vector2> {
        noisy(
            (0..=90).map(|index| {
                let angle = index as f64 / 90.0 * std::f64::consts::TAU;
                Vector2::new(80.0 + 60.0 * angle.cos(), 90.0 + 60.0 * angle.sin())
            }),
            1.2,
        )
    }

    fn ellipse_points() -> Vec<Vector2> {
        let angle: f64 = 0.5;
        let (sin, cos) = angle.sin_cos();
        noisy(
            (0..=100).map(|index| {
                let t = index as f64 / 100.0 * std::f64::consts::TAU;
                let x = 110.0 * t.cos();
                let y = 55.0 * t.sin();
                Vector2::new(200.0 + x * cos - y * sin, 120.0 + x * sin + y * cos)
            }),
            1.0,
        )
    }

    fn rectangle_points() -> Vec<Vector2> {
        let corners = [
            Vector2::new(20.0, 30.0),
            Vector2::new(240.0, 10.0),
            Vector2::new(260.0, 140.0),
            Vector2::new(30.0, 170.0),
        ];
        let mut points = Vec::new();
        for index in 0..4 {
            let start = corners[index];
            let end = corners[(index + 1) % 4];
            for step in 0..25 {
                let t = step as f64 / 25.0;
                points.push(start + (end - start) * t);
            }
        }
        noisy(points, 1.2)
    }

    fn triangle_points() -> Vec<Vector2> {
        let corners = [
            Vector2::new(40.0, 180.0),
            Vector2::new(150.0, 20.0),
            Vector2::new(270.0, 170.0),
        ];
        let mut points = Vec::new();
        for index in 0..3 {
            let start = corners[index];
            let end = corners[(index + 1) % 3];
            for step in 0..30 {
                let t = step as f64 / 30.0;
                points.push(start + (end - start) * t);
            }
        }
        noisy(points, 1.5)
    }

    fn pentagon_points() -> Vec<Vector2> {
        let corners: Vec<Vector2> = (0..5)
            .map(|index| {
                let angle = index as f64 / 5.0 * std::f64::consts::TAU - 0.3;
                Vector2::new(200.0 + 100.0 * angle.cos(), 200.0 + 100.0 * angle.sin())
            })
            .collect();
        let mut points = Vec::new();
        for index in 0..5 {
            let start = corners[index];
            let end = corners[(index + 1) % 5];
            for step in 0..25 {
                let t = step as f64 / 25.0;
                points.push(start + (end - start) * t);
            }
        }
        noisy(points, 1.3)
    }

    fn arc_points() -> Vec<Vector2> {
        noisy(
            (0..=60).map(|index| {
                let angle =
                    std::f64::consts::PI * 0.15 + index as f64 / 60.0 * std::f64::consts::PI * 0.7;
                Vector2::new(60.0 * angle.cos(), 60.0 * angle.sin())
            }),
            0.8,
        )
    }

    #[test]
    fn recognizes_line() {
        let shape = fit_shape(&line_points()).expect("line");
        assert!(matches!(shape, Shape::Line(_)), "{shape:?}");
    }

    #[test]
    fn recognizes_circle() {
        let shape = fit_shape(&circle_points()).expect("circle");
        let Shape::Ellipse(ellipse) = shape else {
            panic!("expected ellipse, got {shape:?}");
        };
        let ratio = ellipse.radii.x / ellipse.radii.y;
        assert!((ratio - 1.0).abs() < 0.1, "radii: {:?}", ellipse.radii);
    }

    #[test]
    fn recognizes_ellipse() {
        let shape = fit_shape(&ellipse_points()).expect("ellipse");
        let Shape::Ellipse(ellipse) = shape else {
            panic!("expected ellipse, got {shape:?}");
        };
        assert!(
            (ellipse.radii.x - 110.0).abs() < 12.0 && (ellipse.radii.y - 55.0).abs() < 12.0,
            "radii: {:?}",
            ellipse.radii
        );
    }

    #[test]
    fn recognizes_rectangle() {
        let shape = fit_shape(&rectangle_points()).expect("rectangle");
        assert!(matches!(shape, Shape::Rectangle(_)), "{shape:?}");
    }

    #[test]
    fn recognizes_triangle() {
        let shape = fit_shape(&triangle_points()).expect("triangle");
        let Shape::Polygon(polygon) = shape else {
            panic!("expected polygon, got {shape:?}");
        };
        assert_eq!(polygon.path.len() + 1, 3);
    }

    #[test]
    fn recognizes_pentagon() {
        let shape = fit_shape(&pentagon_points()).expect("pentagon");
        let Shape::Polygon(polygon) = shape else {
            panic!("expected polygon, got {shape:?}");
        };
        assert_eq!(polygon.path.len() + 1, 5);
    }

    #[test]
    fn recognizes_hexagon() {
        let corners: Vec<Vector2> = (0..6)
            .map(|index| {
                let angle = index as f64 / 6.0 * std::f64::consts::TAU + 0.2;
                Vector2::new(220.0 + 90.0 * angle.cos(), 180.0 + 90.0 * angle.sin())
            })
            .collect();
        let mut points = Vec::new();
        for index in 0..6 {
            let start = corners[index];
            let end = corners[(index + 1) % 6];
            for step in 0..25 {
                let t = step as f64 / 25.0;
                points.push(start + (end - start) * t);
            }
        }

        let shape = fit_shape(&noisy(points, 1.5)).expect("hexagon");
        let Shape::Polygon(polygon) = shape else {
            panic!("expected polygon, got {shape:?}");
        };
        assert_eq!(polygon.path.len() + 1, 6);
    }

    #[test]
    fn recognizes_rough_line() {
        let points = noisy(
            (0..=40).map(|index| {
                let t = index as f64 / 40.0;
                Vector2::new(t * 300.0, t * 40.0)
            }),
            4.0,
        );
        let shape = fit_shape(&points).expect("rough line");
        assert!(matches!(shape, Shape::Line(_)), "{shape:?}");
    }

    #[test]
    fn recognizes_arc() {
        let shape = fit_shape(&arc_points()).expect("arc");
        assert!(matches!(shape, Shape::CubicBezier(_)), "{shape:?}");
    }

    #[test]
    fn ignores_zigzag() {
        let points = noisy(
            (0..=40).map(|index| {
                let t = index as f64;
                Vector2::new(t * 6.0, if index % 2 == 0 { 0.0 } else { 40.0 })
            }),
            0.5,
        );
        assert!(fit_shape(&points).is_none());
    }

    #[test]
    fn recognizes_circle_at_large_coordinates() {
        let points = noisy(
            (0..=90).map(|index| {
                let angle = index as f64 / 90.0 * std::f64::consts::TAU;
                Vector2::new(25000.0 + 60.0 * angle.cos(), 25000.0 + 60.0 * angle.sin())
            }),
            1.0,
        );
        let shape = fit_shape(&points).expect("circle at large coords");
        assert!(matches!(shape, Shape::Ellipse(_)), "{shape:?}");
    }

    #[test]
    fn recognizes_overshot_circle() {
        let points = noisy(
            (0..=105).map(|index| {
                let angle = index as f64 / 90.0 * std::f64::consts::TAU;
                Vector2::new(100.0 + 60.0 * angle.cos(), 100.0 + 60.0 * angle.sin())
            }),
            1.0,
        );
        let shape = fit_shape(&points).expect("overshot circle");
        assert!(matches!(shape, Shape::Ellipse(_)), "{shape:?}");
    }

    #[test]
    fn rejects_self_intersecting_star_polygon() {
        // 5-pointed star (winding number 2)
        let star = vec![
            Vector2::new(100.0, 0.0),
            Vector2::new(159.0, 181.0),
            Vector2::new(5.0, 69.0),
            Vector2::new(195.0, 69.0),
            Vector2::new(41.0, 181.0),
        ];
        assert!(!is_convex(&star));
    }

    #[test]
    fn recognizes_single_stroke_arrow() {
        // Shaft from (0, 100) to (160, 100), then backward wing to (140, 82)
        let mut points: Vec<Vector2> = (0..=20)
            .map(|i| Vector2::new(i as f64 * 8.0, 100.0))
            .collect();
        points.extend([
            Vector2::new(152.0, 92.0),
            Vector2::new(142.0, 84.0),
            Vector2::new(134.0, 78.0),
        ]);
        let shape = fit_shape(&points).expect("arrow shape");
        assert!(matches!(shape, Shape::Arrow(_)), "got {shape:?}");
    }
}
