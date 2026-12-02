// Imports
use super::buildable::{Buildable, BuilderCreator, BuilderProgress};
use crate::PenEvent;
use crate::eventresult::EventPropagation;
use crate::penpath::{Element, Segment};
use crate::shapes::CubicBezier;
use crate::style::Composer;
use crate::{Constraints, EventResult};
use crate::{PenPath, Style};
use p2d::bounding_volume::{Aabb, BoundingVolume};
use piet::RenderContext;
use std::time::Instant;

#[derive(Debug, Clone)]
pub(crate) enum PenPathCurvedBuilderState {
    Start,
    During,
}

#[derive(Debug, Clone)]
/// Pen path curved builder.
pub struct PenPathCurvedBuilder {
    state: PenPathCurvedBuilderState,
    /// Buffered elements, which are filled up by new pen events and used to build path segments.
    buffer: Vec<Element>,
    /// the index of the current first unprocessed buffer element.
    i: usize,
}

impl BuilderCreator for PenPathCurvedBuilder {
    fn start(element: Element, _now: Instant) -> Self {
        Self {
            state: PenPathCurvedBuilderState::Start,
            buffer: vec![element],
            i: 0,
        }
    }
}

impl Buildable for PenPathCurvedBuilder {
    type Emit = Segment;

    fn handle_event(
        &mut self,
        event: PenEvent,
        _now: Instant,
        _constraints: Constraints,
    ) -> EventResult<BuilderProgress<Self::Emit>> {
        let progress = match (&mut self.state, event) {
            (PenPathCurvedBuilderState::Start, PenEvent::Down { element, .. }) => {
                self.buffer.push(element);

                match self.try_build_segments_start() {
                    Some(segments) => {
                        // Here we have enough elements to switch into during state

                        self.state = PenPathCurvedBuilderState::During;
                        BuilderProgress::EmitContinue(segments)
                    }
                    None => BuilderProgress::InProgress,
                }
            }
            (PenPathCurvedBuilderState::During, PenEvent::Down { element, .. }) => {
                self.buffer.push(element);

                match self.try_build_segments_during() {
                    Some(shapes) => BuilderProgress::EmitContinue(shapes),
                    None => BuilderProgress::InProgress,
                }
            }
            (_, PenEvent::Up { element, .. }) => {
                self.buffer.push(element);

                let segments = self.try_build_segments_end();
                self.reset();

                BuilderProgress::Finished(segments)
            }
            (_, PenEvent::Proximity { .. })
            | (_, PenEvent::KeyPressed { .. })
            | (_, PenEvent::Text { .. }) => BuilderProgress::InProgress,
            (_, PenEvent::Cancel) => {
                self.reset();

                BuilderProgress::Finished(vec![])
            }
        };

        EventResult {
            handled: true,
            propagate: EventPropagation::Stop,
            progress,
        }
    }

    fn bounds(&self, style: &Style, _zoom: f64) -> Option<Aabb> {
        let stroke_width = style.stroke_width();

        if self.buffer.is_empty() || self.buffer.len().saturating_sub(1) < self.i {
            return None;
        }

        Some(
            self.buffer[self.i..]
                .iter()
                .fold(Aabb::new_invalid(), |mut acc, x| {
                    acc.take_point(x.pos);
                    acc
                })
                .loosened(stroke_width),
        )
    }

    fn draw_styled(&self, cx: &mut piet_cairo::CairoRenderContext, style: &Style, _zoom: f64) {
        if self.buffer.len().saturating_sub(1) < self.i {
            return;
        }

        cx.save().unwrap();

        let pen_path = match &self.state {
            PenPathCurvedBuilderState::Start => {
                PenPath::try_from_elements(self.buffer[self.i..].iter().copied())
            }
            // Skipping the first buffer element as that is the not drained by the segment builder
            // and is the prev element in the "During" state
            PenPathCurvedBuilderState::During => {
                PenPath::try_from_elements(self.buffer[self.i..].iter().skip(1).copied())
            }
        };

        if let Some(pen_path) = pen_path {
            pen_path.draw_composed(cx, style);
        }

        cx.restore().unwrap();
    }

    fn buffered_points(&self) -> Vec<p2d::math::Vector2> {
        let slice = self.buffer.get(self.i..).unwrap_or(&[]);
        match &self.state {
            PenPathCurvedBuilderState::Start => slice.iter().map(|el| el.pos).collect(),
            PenPathCurvedBuilderState::During => slice.iter().skip(1).map(|el| el.pos).collect(),
        }
    }
}

impl PenPathCurvedBuilder {
    fn try_build_segments_start(&mut self) -> Option<Vec<Segment>> {
        if self.buffer.len().saturating_sub(1) > self.i {
            let segment = Segment::LineTo {
                end: self.buffer[self.i],
            };

            Some(vec![segment])
        } else {
            None
        }
    }

    fn try_build_segments_during(&mut self) -> Option<Vec<Segment>> {
        if self.buffer.len().saturating_sub(1) < self.i + 3 {
            return None;
        }

        let mut segments = vec![];

        while self.buffer.len().saturating_sub(1) >= self.i + 3 {
            if let Some(cubbez) = CubicBezier::new_w_catmull_rom(
                self.buffer[self.i].pos,
                self.buffer[self.i + 1].pos,
                self.buffer[self.i + 2].pos,
                self.buffer[self.i + 3].pos,
            ) {
                let segment = Segment::CubBezTo {
                    cp1: cubbez.cp1,
                    cp2: cubbez.cp2,
                    end: Element {
                        pos: cubbez.end,
                        ..self.buffer[self.i + 2]
                    },
                };

                self.i += 1;

                segments.push(segment);
            } else {
                let segment = Segment::LineTo {
                    end: self.buffer[self.i + 2],
                };

                self.i += 1;

                segments.push(segment);
            }
        }

        Some(segments)
    }

    fn try_build_segments_end(&mut self) -> Vec<Segment> {
        if self.buffer.len() < 2 {
            self.reset();
            return Vec::new();
        }
        let buffer_last_pos = self.buffer.len() - 1;
        let mut segments: Vec<Segment> = vec![];
        let mut emitted_catmull = self.i > 0;

        while buffer_last_pos >= self.i + 3 {
            if let Some(cubbez) = CubicBezier::new_w_catmull_rom(
                self.buffer[self.i].pos,
                self.buffer[self.i + 1].pos,
                self.buffer[self.i + 2].pos,
                self.buffer[self.i + 3].pos,
            ) {
                let segment = Segment::CubBezTo {
                    cp1: cubbez.cp1,
                    cp2: cubbez.cp2,
                    end: Element {
                        pos: cubbez.end,
                        ..self.buffer[self.i + 2]
                    },
                };

                self.i += 1;
                emitted_catmull = true;
                segments.push(segment);
            } else {
                let segment = Segment::LineTo {
                    end: self.buffer[self.i + 2],
                };

                self.i += 1;
                emitted_catmull = true;
                segments.push(segment);
            }
        }

        let next_idx = if emitted_catmull { self.i + 2 } else { 1 };
        for idx in next_idx..=buffer_last_pos {
            segments.push(Segment::LineTo {
                end: self.buffer[idx],
            });
        }

        self.reset();

        segments
    }

    fn reset(&mut self) {
        self.buffer.clear();
        self.i = 0;
        self.state = PenPathCurvedBuilderState::Start;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p2d::math::Vector2;

    #[test]
    fn curved_builder_reset_and_end_preserves_trailing_points() {
        let now = Instant::now();
        let mut builder = PenPathCurvedBuilder::start(Element::new(Vector2::new(0.0, 0.0), 0.5), now);
        for k in 1..=5 {
            let _ = builder.handle_event(
                PenEvent::Down {
                    element: Element::new(Vector2::new(k as f64 * 10.0, k as f64 * 2.0), 0.5),
                    modifier_keys: Default::default(),
                },
                now,
                Constraints::default(),
            );
        }
        let end_res = builder.handle_event(
            PenEvent::Up {
                element: Element::new(Vector2::new(60.0, 12.0), 0.5),
                modifier_keys: Default::default(),
            },
            now,
            Constraints::default(),
        );
        match end_res.progress {
            BuilderProgress::Finished(segs) => {
                assert!(!segs.is_empty());
                assert_eq!(segs.last().unwrap().end().pos, Vector2::new(60.0, 12.0));
            }
            other => panic!("Expected Finished segments, got {other:?}"),
        }
        assert_eq!(builder.i, 0);
        assert!(builder.buffer.is_empty());
    }
}
