// Imports
use super::{Line, Shapeable};
use crate::Transformable;
use crate::ext::{DPose2Ext, Vector2Ext};
use p2d::bounding_volume::Aabb;
use p2d::glamx::prelude::DPose2;
use p2d::math::Vector2;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename = "polygon")]
/// A Polygon.
pub struct Polygon {
    /// The polygon start
    #[serde(rename = "start")]
    pub start: Vector2,
    /// The polygon path
    #[serde(rename = "path")]
    pub path: Vec<Vector2>,
}

impl Transformable for Polygon {
    fn translate(&mut self, offset: Vector2) {
        self.start += offset;
        for p in &mut self.path {
            *p += offset;
        }
    }

    fn rotate(&mut self, angle: f64, center: Vector2) {
        let pose = DPose2::from_rotation_wrt_center(angle, center);
        self.start = pose.transform_point(self.start);
        for p in &mut self.path {
            *p = pose.transform_point(*p);
        }
    }

    fn scale(&mut self, scale: Vector2) {
        self.start *= scale;
        for p in &mut self.path {
            *p *= scale;
        }
    }
}

impl Shapeable for Polygon {
    fn bounds(&self) -> Aabb {
        let mut bounds = Aabb::new(self.start, self.start);
        for p in &self.path {
            bounds.take_point(*p);
        }
        bounds
    }

    fn hitboxes(&self) -> Vec<Aabb> {
        let mut hitboxes = Vec::with_capacity(self.path.len() + 1);
        hitboxes.push(Aabb::new(self.start, self.start));

        let mut prev = self.start;
        for p in &self.path {
            let n_splits = super::hitbox_elems_for_shape_len((p - prev).length());
            let line = Line::new(prev, *p);
            hitboxes.extend(line.split(n_splits).into_iter().map(|line| line.bounds()));
            prev = *p;
        }
        let closing_n_splits = super::hitbox_elems_for_shape_len((self.start - prev).length());
        let closing_line = Line::new(prev, self.start);
        hitboxes.extend(
            closing_line
                .split(closing_n_splits)
                .into_iter()
                .map(|line| line.bounds()),
        );

        hitboxes
    }

    fn outline_path(&self) -> kurbo::BezPath {
        let iter = std::iter::once(kurbo::PathEl::MoveTo(self.start.to_kurbo_point())).chain(
            self.path
                .iter()
                .map(|p| kurbo::PathEl::LineTo(p.to_kurbo_point())),
        );
        let mut path = kurbo::BezPath::from_iter(iter);
        path.close_path();
        path
    }
}

impl Polygon {
    /// A new polygon
    pub fn new(start: Vector2) -> Self {
        Self {
            start,
            path: Vec::new(),
        }
    }
}

impl Extend<Vector2> for Polygon {
    fn extend<T: IntoIterator<Item = Vector2>>(&mut self, iter: T) {
        self.path.extend(iter);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polygon_hitboxes_splits_closing_edge() {
        let mut poly = Polygon::new(Vector2::new(0.0, 0.0));
        poly.extend([Vector2::new(100.0, 0.0), Vector2::new(100.0, 100.0)]);
        let hitboxes = poly.hitboxes();
        // The long edges (each >= 100px) and closing diagonal (~141px) are subdivided.
        assert!(hitboxes.len() > 3);
        let closing_mid = Vector2::new(50.0, 50.0);
        assert!(hitboxes.iter().any(|hb| hb.contains_local_point(closing_mid.into())));
    }
}
