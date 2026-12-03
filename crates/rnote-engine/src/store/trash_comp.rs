// Imports
use super::chrono_comp::StrokeLayer;
use super::{StrokeKey, StrokeStore};
use crate::WidgetFlags;
use crate::strokes::{BrushStroke, Stroke};
use p2d::bounding_volume::{Aabb, BoundingVolume};
use rnote_compose::PenPath;
use rnote_compose::shapes::Shapeable;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default, rename = "trash_component")]
pub struct TrashComponent {
    #[serde(rename = "trashed")]
    pub trashed: bool,
}

impl Default for TrashComponent {
    fn default() -> Self {
        Self { trashed: false }
    }
}

/// Systems that are related to trashing.
impl StrokeStore {
    /// Rebuild the slotmap with empty trash components with the keys returned from the stroke components.
    pub(crate) fn rebuild_trash_components_slotmap(&mut self) {
        self.trash_components = Arc::new(slotmap::SecondaryMap::new());
        self.stroke_components.keys().for_each(|key| {
            Arc::make_mut(&mut self.trash_components)
                .insert(key, Arc::new(TrashComponent::default()));
        });
    }

    /// Ability if trashing is supported.
    #[allow(unused)]
    pub(crate) fn can_trash(&self, key: StrokeKey) -> bool {
        self.trash_components.get(key).is_some()
    }

    pub(crate) fn trashed(&self, key: StrokeKey) -> Option<bool> {
        self.trash_components.get(key).map(|t| t.trashed)
    }

    pub(crate) fn set_trashed(&mut self, key: StrokeKey, trash: bool) {
        if let Some(trash_comp) = Arc::make_mut(&mut self.trash_components)
            .get_mut(key)
            .map(Arc::make_mut)
        {
            trash_comp.trashed = trash;
            if trash {
                if let Some(render_comp) = self.render_components.get_mut(key) {
                    #[cfg(feature = "ui")]
                    {
                        render_comp.rendernodes.clear();
                        render_comp.animation_rendernodes.clear();
                    }
                    render_comp.images.clear();
                    render_comp.needs_rerender = false;
                    render_comp.state = super::render_comp::RenderCompState::Dirty;
                }
            }
            self.update_chrono_to_last(key);
        }
    }

    pub(crate) fn set_trashed_keys(&mut self, keys: &[StrokeKey], trash: bool) {
        keys.iter().for_each(|&key| {
            self.set_selected(key, false);
            self.set_trashed(key, trash);
            self.update_chrono_to_last(key);
        });
    }

    pub(crate) fn trashed_keys_unordered(&self) -> Vec<StrokeKey> {
        self.stroke_components
            .keys()
            .filter(|&key| self.trashed(key).unwrap_or(false))
            .collect()
    }

    /// Removes all trashed strokes permanently from the store.
    #[allow(unused)]
    pub(crate) fn remove_trashed_strokes(&mut self) -> Vec<Stroke> {
        self.trashed_keys_unordered()
            .into_iter()
            .filter_map(|k| self.remove_stroke(k))
            .collect()
    }

    /// Trash strokes that collide with the given bounds.
    pub(crate) fn trash_colliding_strokes(
        &mut self,
        eraser_bounds: Aabb,
        viewport: Aabb,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();

        self.stroke_keys_as_rendered_intersecting_bounds(viewport)
            .into_iter()
            .for_each(|key| {
                let mut trash_current_stroke = false;

                if let Some(stroke) = self.stroke_components.get(key) {
                    match stroke.as_ref() {
                        Stroke::BrushStroke(_) | Stroke::ShapeStroke(_) => {
                            // First check if eraser even intersects stroke bounds, avoiding unnecessary work
                            if eraser_bounds.intersects(&stroke.bounds()) {
                                for hitbox in stroke.hitboxes().into_iter() {
                                    if eraser_bounds.intersects(&hitbox) {
                                        trash_current_stroke = true;

                                        break;
                                    }
                                }
                            }
                        }
                        // Ignore other strokes when trashing with the Eraser
                        Stroke::TextStroke(_) | Stroke::VectorImage(_) | Stroke::BitmapImage(_) => {
                        }
                    }
                }

                if trash_current_stroke {
                    self.set_trashed(key, true);
                    widget_flags.store_modified = true;
                    widget_flags.resize = true;
                }
            });

        widget_flags
    }

    /// Remove colliding stroke segments with the given bounds.
    /// The stroke is then split. Strokes that don't have segments are trashed completely.
    ///
    /// Returns the keys of all created or modified strokes.
    ///
    /// The returned strokes need to update their rendering.
    pub(crate) fn split_colliding_strokes(
        &mut self,
        eraser_bounds: Aabb,
        _viewport: Aabb,
    ) -> (Vec<StrokeKey>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        let mut modified_keys = vec![];

        let candidate_keys: Vec<StrokeKey> = self
            .key_tree
            .keys_intersecting_bounds(eraser_bounds)
            .into_iter()
            .filter(|&key| !self.trashed(key).unwrap_or(false))
            .collect();

        enum PendingAction {
            Trash(StrokeKey),
            SplitBrush {
                key: StrokeKey,
                first_split: Option<PenPath>,
                new_strokes: Vec<(Stroke, StrokeLayer)>,
            },
        }

        let mut actions = Vec::new();

        for key in candidate_keys {
            let Some(stroke) = self.stroke_components.get(key) else {
                continue;
            };
            let Some(chrono_comp) = self.chrono_components.get(key) else {
                continue;
            };
            let stroke_bounds = stroke.bounds();
            if !eraser_bounds.intersects(&stroke_bounds) {
                continue;
            }

            match stroke.as_ref() {
                Stroke::BrushStroke(brushstroke) => {
                    if brushstroke.path.segments.is_empty() {
                        if brushstroke
                            .hitboxes()
                            .iter()
                            .any(|hb| eraser_bounds.intersects(hb))
                        {
                            actions.push(PendingAction::Trash(key));
                        }
                        continue;
                    }

                    let mut hits = brushstroke
                        .path
                        .hittest(&eraser_bounds, brushstroke.style.stroke_width() * 0.5)
                        .into_iter();

                    if let Some(first_hit) = hits.next() {
                        let mut split = Vec::new();
                        let mut prev = first_hit;
                        for hit in hits {
                            let split_slice = &brushstroke.path.segments[prev..hit];

                            // skip splits that don't have at least two segments (one's end as path start, one additional)
                            if split_slice.len() > 1 {
                                split.push(split_slice.to_vec());
                            }

                            prev = hit;
                        }

                        // Catch the last
                        let last_split = &brushstroke.path.segments[prev..];
                        if last_split.len() > 1 {
                            split.push(last_split.to_vec());
                        }

                        let mut new_strokes = Vec::with_capacity(split.len());
                        for next_split in split {
                            let mut next_split_iter = next_split.into_iter();
                            let next_start = next_split_iter.next().unwrap().end();

                            new_strokes.push((
                                Stroke::BrushStroke(BrushStroke::from_penpath(
                                    PenPath::new_w_segments(next_start, next_split_iter),
                                    brushstroke.style.clone(),
                                )),
                                chrono_comp.layer,
                            ));
                        }

                        let first_slice = &brushstroke.path.segments[..first_hit];
                        let first_split = if !first_slice.is_empty() {
                            Some(PenPath::new_w_segments(
                                brushstroke.path.start,
                                first_slice.to_vec(),
                            ))
                        } else {
                            None
                        };

                        actions.push(PendingAction::SplitBrush {
                            key,
                            first_split,
                            new_strokes,
                        });
                    }
                }
                Stroke::ShapeStroke(_) => {
                    if stroke
                        .hitboxes()
                        .iter()
                        .any(|hitbox_elem| eraser_bounds.intersects(hitbox_elem))
                    {
                        actions.push(PendingAction::Trash(key));
                    }
                }
                // Ignore other strokes when trashing with the Eraser
                Stroke::TextStroke(_) | Stroke::VectorImage(_) | Stroke::BitmapImage(_) => {}
            }
        }

        let mut any_changed = false;
        for action in actions {
            any_changed = true;
            match action {
                PendingAction::Trash(key) => {
                    self.set_trashed(key, true);
                }
                PendingAction::SplitBrush {
                    key,
                    first_split,
                    new_strokes,
                } => {
                    if let Some(new_path) = first_split {
                        if let Some(Stroke::BrushStroke(brushstroke)) = self.get_stroke_mut(key) {
                            brushstroke.replace_path(new_path);
                            let new_bounds = brushstroke.bounds();
                            self.key_tree.update_with_key(key, new_bounds);
                            self.set_rendering_dirty(key);
                            modified_keys.push(key);
                        }
                    } else {
                        self.set_trashed(key, true);
                    }

                    for (new_stroke, layer) in new_strokes {
                        modified_keys.push(self.insert_stroke(new_stroke, Some(layer)));
                    }
                }
            }
        }

        if any_changed {
            widget_flags.store_modified = true;
            widget_flags.resize = true;
        }

        (modified_keys, widget_flags)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p2d::math::Vector2;
    use rnote_compose::Style;
    use rnote_compose::penpath::{Element, Segment};

    #[test]
    fn split_colliding_strokes_splits_brushstroke_and_handles_single_dot() {
        let mut store = StrokeStore::default();

        // Multi-segment stroke passing through x = 50.0..60.0
        let path = PenPath::new_w_segments(
            Element::new(Vector2::new(0.0, 0.0), 0.5),
            [
                Segment::LineTo {
                    end: Element::new(Vector2::new(30.0, 0.0), 0.5),
                },
                Segment::LineTo {
                    end: Element::new(Vector2::new(55.0, 0.0), 0.5),
                },
                Segment::LineTo {
                    end: Element::new(Vector2::new(90.0, 0.0), 0.5),
                },
                Segment::LineTo {
                    end: Element::new(Vector2::new(120.0, 0.0), 0.5),
                },
            ],
        );
        let long_key = store.insert_stroke(
            Stroke::BrushStroke(BrushStroke::from_penpath(path, Style::default())),
            None,
        );

        // Single-dot brushstroke at (200, 200)
        let dot_path = PenPath::new(Element::new(Vector2::new(200.0, 200.0), 0.5));
        let dot_key = store.insert_stroke(
            Stroke::BrushStroke(BrushStroke::from_penpath(dot_path, Style::default())),
            None,
        );

        let viewport = Aabb::new(Vector2::new(-100.0, -100.0), Vector2::new(500.0, 500.0));
        let eraser_mid = Aabb::new(Vector2::new(40.0, -10.0), Vector2::new(70.0, 10.0));
        let (modified, _) = store.split_colliding_strokes(eraser_mid, viewport);
        assert!(!modified.is_empty());
        assert_eq!(store.trashed(dot_key), Some(false));
        assert_eq!(store.trashed(long_key), Some(false));

        let eraser_dot = Aabb::new(Vector2::new(195.0, 195.0), Vector2::new(205.0, 205.0));
        let (modified_dot, _) = store.split_colliding_strokes(eraser_dot, viewport);
        assert!(modified_dot.is_empty());
        assert_eq!(store.trashed(dot_key), Some(true));
    }
}
