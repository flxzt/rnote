// Imports
use crate::engine::{EngineView, EngineViewMut};
use crate::store::StrokeKey;
use crate::{DrawableOnDoc, WidgetFlags};
use p2d::bounding_volume::{Aabb, BoundingVolume};
use p2d::math::Vector2;
use piet::RenderContext;
use rnote_compose::color;
use rnote_compose::eventresult::{EventPropagation, EventResult};
use rnote_compose::ext::AabbExt;
use rnote_compose::penevent::{PenEvent, PenProgress};
use rnote_compose::shapes::Shapeable;
use std::time::Instant;

#[derive(Debug, Default)]
pub(super) struct HtmlArtifactTool {
    hovered_key: Option<StrokeKey>,
    down_pos: Option<Vector2>,
}

impl HtmlArtifactTool {
    fn find_artifact_at_mut(engine_view: &EngineViewMut, pos: Vector2) -> Option<StrokeKey> {
        let keys = engine_view
            .store
            .stroke_keys_as_rendered_intersecting_bounds(Aabb::new(
                pos.into(),
                pos.into(),
            ));
        keys.into_iter().rev().find(|&key| {
            engine_view.store.get_stroke_ref(key).is_some_and(|stroke| {
                stroke.html_source().is_some()
                    && stroke
                        .hitboxes()
                        .iter()
                        .any(|hb| hb.contains_local_point(pos.into()))
            })
        })
    }

    pub(super) fn handle_event(
        &mut self,
        event: PenEvent,
        _now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        let handled = EventResult {
            handled: true,
            propagate: EventPropagation::Stop,
            progress: PenProgress::Idle,
        };
        match event {
            PenEvent::Proximity { element, .. } => {
                let hit = Self::find_artifact_at_mut(engine_view, element.pos);
                if hit != self.hovered_key {
                    self.hovered_key = hit;
                    widget_flags.redraw = true;
                }
                (handled, widget_flags)
            }
            PenEvent::Down { element, .. } => {
                self.down_pos = Some(element.pos);
                let hit = Self::find_artifact_at_mut(engine_view, element.pos);
                if hit != self.hovered_key {
                    self.hovered_key = hit;
                    widget_flags.redraw = true;
                }
                (handled, widget_flags)
            }
            PenEvent::Up { element, .. } => {
                let Some(down_pos) = self.down_pos.take() else {
                    return (handled, widget_flags);
                };
                if !element.pos.x.is_finite()
                    || !element.pos.y.is_finite()
                    || !down_pos.x.is_finite()
                    || !down_pos.y.is_finite()
                {
                    return (handled, widget_flags);
                }
                let max_click_dist = 16.0 / engine_view.camera.total_zoom().max(0.1);
                if (element.pos - down_pos).length() > max_click_dist {
                    return (handled, widget_flags);
                }
                let hit = Self::find_artifact_at_mut(engine_view, element.pos)
                    .or_else(|| Self::find_artifact_at_mut(engine_view, down_pos));
                self.hovered_key = hit;
                widget_flags.open_artifact_editor =
                    Some((hit, [down_pos[0].round() as i32, down_pos[1].round() as i32]));
                widget_flags.redraw = true;
                (
                    EventResult {
                        handled: true,
                        propagate: EventPropagation::Stop,
                        progress: PenProgress::Finished,
                    },
                    widget_flags,
                )
            }
            PenEvent::Cancel => {
                self.down_pos = None;
                self.hovered_key = None;
                widget_flags.redraw = true;
                (handled, widget_flags)
            }
            PenEvent::KeyPressed { .. } | PenEvent::Text { .. } => (
                EventResult {
                    handled: false,
                    propagate: EventPropagation::Proceed,
                    progress: PenProgress::Idle,
                },
                widget_flags,
            ),
        }
    }
}

impl DrawableOnDoc for HtmlArtifactTool {
    fn bounds_on_doc(&self, engine_view: &EngineView) -> Option<Aabb> {
        let zoom = engine_view.camera.total_zoom();
        let safe_zoom = if zoom.is_finite() { zoom.max(0.1) } else { 1.0 };
        self.hovered_key
            .filter(|&key| engine_view.store.trashed(key) == Some(false))
            .and_then(|key| engine_view.store.get_stroke_ref(key))
            .map(|stroke| stroke.bounds().loosened(4.0 / safe_zoom))
    }

    fn draw_on_doc(
        &self,
        cx: &mut piet_cairo::CairoRenderContext,
        engine_view: &EngineView,
    ) -> anyhow::Result<()> {
        let Some(key) = self.hovered_key else {
            return Ok(());
        };
        if engine_view.store.trashed(key) != Some(false) {
            return Ok(());
        }
        let Some(stroke) = engine_view.store.get_stroke_ref(key) else {
            return Ok(());
        };
        let bounds = stroke.bounds();
        let zoom = engine_view.camera.total_zoom();
        let safe_zoom = if zoom.is_finite() { zoom.max(0.1) } else { 1.0 };
        let rect = bounds.loosened(2.0 / safe_zoom).to_kurbo_rect();
        let stroke_style = piet::StrokeStyle::new().dash_pattern(&[6.0, 4.0]);
        cx.stroke_styled(
            rect,
            &color::GNOME_BLUES[2],
            2.0 / safe_zoom,
            &stroke_style,
        );
        Ok(())
    }
}
