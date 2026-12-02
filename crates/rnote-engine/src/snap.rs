// Imports
use crate::StrokeStore;
use crate::store::StrokeKey;
use crate::strokes::Stroke;
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use rnote_compose::shapes::Shape;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SnapCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl SnapCorner {
    /// Determine the corner for the position to snap to depending on to which corner of the bounds it is closest to.
    pub fn determine_from_bounds(bounds: Aabb, pos: Vector2) -> Self {
        let dist_left = (pos[0] - bounds.mins[0]).abs();
        let dist_right = (pos[0] - bounds.maxs[0]).abs();
        let dist_top = (pos[1] - bounds.mins[1]).abs();
        let dist_bottom = (pos[1] - bounds.maxs[1]).abs();

        let snap_left = dist_left < dist_right;
        let snap_top = dist_top < dist_bottom;

        match (snap_left, snap_top) {
            (true, true) => Self::TopLeft,
            (true, false) => Self::BottomLeft,
            (false, true) => Self::TopRight,
            (false, false) => Self::BottomRight,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapTargetKind {
    Endpoint,
    Corner,
    Midpoint,
    Center,
}

#[derive(Debug, Clone, Copy)]
pub struct SnapTarget {
    pub pos: Vector2,
    pub kind: SnapTargetKind,
}

fn collect_stroke_snap_targets(stroke: &Stroke, out: &mut Vec<SnapTarget>) {
    match stroke {
        Stroke::ShapeStroke(ss) => match &ss.shape {
            Shape::Line(line) => {
                out.push(SnapTarget {
                    pos: line.start,
                    kind: SnapTargetKind::Endpoint,
                });
                out.push(SnapTarget {
                    pos: line.end,
                    kind: SnapTargetKind::Endpoint,
                });
                out.push(SnapTarget {
                    pos: (line.start + line.end) * 0.5,
                    kind: SnapTargetKind::Midpoint,
                });
            }
            Shape::Arrow(arrow) => {
                out.push(SnapTarget {
                    pos: arrow.start,
                    kind: SnapTargetKind::Endpoint,
                });
                out.push(SnapTarget {
                    pos: arrow.tip,
                    kind: SnapTargetKind::Endpoint,
                });
                out.push(SnapTarget {
                    pos: (arrow.start + arrow.tip) * 0.5,
                    kind: SnapTargetKind::Midpoint,
                });
            }
            Shape::Rectangle(rect) => {
                let he = rect.cuboid.half_extents;
                let corners = [
                    Vector2::new(-he.x, -he.y),
                    Vector2::new(he.x, -he.y),
                    Vector2::new(he.x, he.y),
                    Vector2::new(-he.x, he.y),
                ];
                for local in corners {
                    out.push(SnapTarget {
                        pos: rect.affine.transform_point2(local),
                        kind: SnapTargetKind::Corner,
                    });
                }
                out.push(SnapTarget {
                    pos: rect.affine.translation,
                    kind: SnapTargetKind::Center,
                });
            }
            Shape::Ellipse(ellipse) => {
                out.push(SnapTarget {
                    pos: ellipse.affine.translation,
                    kind: SnapTargetKind::Center,
                });
                let r = ellipse.radii;
                for local in [
                    Vector2::new(r.x, 0.0),
                    Vector2::new(-r.x, 0.0),
                    Vector2::new(0.0, r.y),
                    Vector2::new(0.0, -r.y),
                ] {
                    out.push(SnapTarget {
                        pos: ellipse.affine.transform_point2(local),
                        kind: SnapTargetKind::Endpoint,
                    });
                }
            }
            Shape::Polygon(poly) => {
                out.push(SnapTarget {
                    pos: poly.start,
                    kind: SnapTargetKind::Corner,
                });
                for &pt in &poly.path {
                    out.push(SnapTarget {
                        pos: pt,
                        kind: SnapTargetKind::Corner,
                    });
                }
            }
            Shape::Polyline(poly) => {
                out.push(SnapTarget {
                    pos: poly.start,
                    kind: SnapTargetKind::Endpoint,
                });
                if let Some(&last) = poly.path.last() {
                    out.push(SnapTarget {
                        pos: last,
                        kind: SnapTargetKind::Endpoint,
                    });
                }
            }
            Shape::QuadraticBezier(qb) => {
                out.push(SnapTarget {
                    pos: qb.start,
                    kind: SnapTargetKind::Endpoint,
                });
                out.push(SnapTarget {
                    pos: qb.end,
                    kind: SnapTargetKind::Endpoint,
                });
            }
            Shape::CubicBezier(cb) => {
                out.push(SnapTarget {
                    pos: cb.start,
                    kind: SnapTargetKind::Endpoint,
                });
                out.push(SnapTarget {
                    pos: cb.end,
                    kind: SnapTargetKind::Endpoint,
                });
            }
        },
        Stroke::BrushStroke(bs) => {
            out.push(SnapTarget {
                pos: bs.path.start.pos,
                kind: SnapTargetKind::Endpoint,
            });
            if let Some(last_seg) = bs.path.segments.last() {
                out.push(SnapTarget {
                    pos: last_seg.end().pos,
                    kind: SnapTargetKind::Endpoint,
                });
            }
        }
        _ => {}
    }
}

/// Finds the closest snap point on existing strokes within `radius` (in document units).
pub fn find_snap_point(
    store: &StrokeStore,
    exclude_key: Option<StrokeKey>,
    query: Vector2,
    radius: f64,
) -> Option<SnapTarget> {
    let search_bounds = Aabb::from_half_extents(query, Vector2::splat(radius));
    let keys = store.stroke_keys_as_rendered_intersecting_bounds(search_bounds);
    let mut candidates = Vec::new();
    let mut best: Option<(f64, SnapTarget)> = None;

    for key in keys {
        if exclude_key == Some(key) {
            continue;
        }
        let Some(stroke) = store.get_stroke_ref(key) else {
            continue;
        };
        candidates.clear();
        collect_stroke_snap_targets(stroke, &mut candidates);

        for target in &candidates {
            let dist = (target.pos - query).length();
            if dist <= radius && best.as_ref().is_none_or(|(best_d, _)| dist < *best_d) {
                best = Some((dist, *target));
            }
        }
    }

    best.map(|(_, target)| target)
}

/// Snaps a newly fitted shape's endpoints to nearby existing stroke points when within `radius`.
/// Returns the adjusted shape and an optional snap indicator position.
pub fn snap_shape_to_store(
    store: &StrokeStore,
    exclude_key: Option<StrokeKey>,
    mut shape: Shape,
    radius: f64,
) -> (Shape, Option<Vector2>) {
    let mut indicator = None;
    match &mut shape {
        Shape::Line(line) => {
            if let Some(target) = find_snap_point(store, exclude_key, line.start, radius) {
                line.start = target.pos;
                indicator = Some(target.pos);
            }
            if let Some(target) = find_snap_point(store, exclude_key, line.end, radius)
                && (target.pos - line.start).length() > 1e-3
            {
                line.end = target.pos;
                indicator = Some(target.pos);
            }
        }
        Shape::Arrow(arrow) => {
            if let Some(target) = find_snap_point(store, exclude_key, arrow.start, radius) {
                arrow.start = target.pos;
                indicator = Some(target.pos);
            }
            if let Some(target) = find_snap_point(store, exclude_key, arrow.tip, radius)
                && (target.pos - arrow.start).length() > 1e-3
            {
                arrow.tip = target.pos;
                indicator = Some(target.pos);
            }
        }
        _ => {}
    }
    (shape, indicator)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strokes::ShapeStroke;
    use rnote_compose::Style;
    use rnote_compose::shapes::Line;

    #[test]
    fn snaps_line_to_existing_endpoint() {
        let mut store = StrokeStore::default();
        let existing = ShapeStroke::new(
            Shape::Line(Line {
                start: Vector2::new(100.0, 100.0),
                end: Vector2::new(300.0, 100.0),
            }),
            Style::default(),
        );
        store.insert_stroke(Stroke::ShapeStroke(existing), None);

        let new_line = Shape::Line(Line {
            start: Vector2::new(306.0, 104.0),
            end: Vector2::new(300.0, 260.0),
        });
        let (snapped, indicator) = snap_shape_to_store(&store, None, new_line, 16.0);
        assert!(indicator.is_some());
        let Shape::Line(line) = snapped else {
            panic!("expected line");
        };
        assert!((line.start - Vector2::new(300.0, 100.0)).length() < 1e-6);
    }

    #[test]
    fn snap_shape_does_not_collapse_line_to_zero_length() {
        let mut store = StrokeStore::default();
        let existing = ShapeStroke::new(
            Shape::Line(Line {
                start: Vector2::new(100.0, 100.0),
                end: Vector2::new(200.0, 100.0),
            }),
            Style::default(),
        );
        store.insert_stroke(Stroke::ShapeStroke(existing), None);

        let short_line = Shape::Line(Line {
            start: Vector2::new(102.0, 102.0),
            end: Vector2::new(112.0, 102.0),
        });
        let (snapped, _) = snap_shape_to_store(&store, None, short_line, 20.0);
        let Shape::Line(line) = snapped else {
            panic!("expected line");
        };
        assert!((line.end - line.start).length() > 1e-3);
    }
}
