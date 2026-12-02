// Imports
use super::PenBehaviour;
use super::PenStyle;
use super::pensconfig::brushconfig::BrushStyle;
use crate::engine::{EngineView, EngineViewMut};
use crate::store::StrokeKey;
use crate::strokes::BrushStroke;
use crate::strokes::ShapeStroke;
use crate::strokes::Stroke;
use crate::{DrawableOnDoc, WidgetFlags};
use p2d::bounding_volume::{Aabb, BoundingVolume};
use p2d::math::Vector2;
use piet::RenderContext;
use rnote_compose::Constraints;
use rnote_compose::Style;
use rnote_compose::builders::buildable::{Buildable, BuilderCreator, BuilderProgress};
use rnote_compose::builders::{
    PenPathBuilderType, PenPathCurvedBuilder, PenPathModeledBuilder, PenPathSimpleBuilder,
};
use rnote_compose::eventresult::{EventPropagation, EventResult};
use rnote_compose::penevent::{KeyboardKey, PenEvent, PenProgress};
use rnote_compose::penpath::{Element, Segment};
use rnote_compose::shapes::fitting::fit_shape;
use rnote_compose::style::smooth::SmoothOptions;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
enum SnappedShapeControl {
    Line,
    ClosedShape {
        center: Vector2,
        initial_dist: f64,
        initial_angle: f64,
        base_shape: rnote_compose::Shape,
    },
    Arc,
}

#[derive(Debug, Clone)]
enum HoldSnapState {
    Armed {
        last_movement: Instant,
    },
    Checked,
    Snapped {
        control: SnappedShapeControl,
        indicator_pos: Option<Vector2>,
        snapped_to_existing: bool,
        freehand_backup: Option<Stroke>,
    },
}

#[derive(Debug)]
enum BrushState {
    Idle,
    Drawing {
        path_builder: Box<dyn Buildable<Emit = Segment>>,
        current_stroke_key: StrokeKey,
        preview_style: Style,
        /// The pen position the hold detection is measured against.
        hold_anchor: Vector2,
        /// Hold-to-snap state for the active stroke.
        hold_snap: HoldSnapState,
    },
}

#[derive(Debug)]
pub struct Brush {
    state: BrushState,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            state: BrushState::Idle,
        }
    }
}

impl PenBehaviour for Brush {
    fn init(&mut self, _engine_view: &EngineView) -> WidgetFlags {
        WidgetFlags::default()
    }

    fn deinit(&mut self) -> WidgetFlags {
        WidgetFlags::default()
    }

    fn style(&self) -> PenStyle {
        PenStyle::Brush
    }

    fn update_state(&mut self, _engine_view: &mut EngineViewMut) -> WidgetFlags {
        WidgetFlags::default()
    }

    fn handle_event(
        &mut self,
        event: PenEvent,
        now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventResult<PenProgress>, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();

        let event_result = match (&mut self.state, event) {
            (BrushState::Idle, PenEvent::Down { element, .. }) => {
                if !element.filter_by_bounds(
                    engine_view
                        .document
                        .bounds()
                        .loosened(Self::INPUT_OVERSHOOT),
                ) {
                    #[cfg(feature = "ui")]
                    {
                        if engine_view.config.pens_config.brush_config.style == BrushStyle::Marker {
                            play_marker_sound(engine_view);
                        } else {
                            trigger_brush_sound(engine_view);
                        }
                    }

                    engine_view
                        .config
                        .pens_config
                        .brush_config
                        .new_style_seeds();

                    let preview_style = Self::get_preview_style(&engine_view.as_im());
                    let brushstroke =
                        Stroke::BrushStroke(BrushStroke::new(element, preview_style.clone()));

                    let current_stroke_key = engine_view.store.insert_stroke(
                        brushstroke,
                        Some(
                            engine_view
                                .config
                                .pens_config
                                .brush_config
                                .layer_for_current_options(),
                        ),
                    );

                    engine_view.store.regenerate_rendering_for_stroke(
                        current_stroke_key,
                        engine_view.camera.viewport(),
                        engine_view.camera.image_scale(),
                    );

                    self.state = BrushState::Drawing {
                        path_builder: new_builder(
                            engine_view.config.pens_config.brush_config.builder_type,
                            element,
                            now,
                        ),
                        current_stroke_key,
                        preview_style,
                        hold_anchor: element.pos,
                        hold_snap: HoldSnapState::Armed { last_movement: now },
                    };

                    // Drive the tick callback so that holding the pen still can be
                    // detected without forcing unnecessary canvas redraws.
                    if !engine_view.animation.frame_in_flight() {
                        let _ = engine_view.animation.claim_frame_silent();
                    }

                    EventResult {
                        handled: true,
                        propagate: EventPropagation::Stop,
                        progress: PenProgress::InProgress,
                    }
                } else {
                    EventResult {
                        handled: false,
                        propagate: EventPropagation::Proceed,
                        progress: PenProgress::Idle,
                    }
                }
            }
            (BrushState::Idle, _) => EventResult {
                handled: false,
                propagate: EventPropagation::Proceed,
                progress: PenProgress::Idle,
            },
            (
                BrushState::Drawing {
                    current_stroke_key,
                    hold_snap,
                    ..
                },
                PenEvent::Cancel,
            ) => {
                if !matches!(hold_snap, HoldSnapState::Snapped { .. })
                    && let Some(Stroke::BrushStroke(brushstroke)) =
                        engine_view.store.get_stroke_mut(*current_stroke_key)
                {
                    brushstroke.style = engine_view
                        .config
                        .pens_config
                        .brush_config
                        .style_for_current_options();
                }

                // Finish up the last stroke
                engine_view
                    .store
                    .update_geometry_for_stroke(*current_stroke_key);
                engine_view.store.regenerate_rendering_for_stroke_threaded(
                    engine_view.tasks_tx.clone(),
                    *current_stroke_key,
                    engine_view.camera.viewport(),
                    engine_view.camera.image_scale(),
                );
                widget_flags |= engine_view
                    .document
                    .resize_autoexpand(engine_view.store, engine_view.camera);

                self.state = BrushState::Idle;

                widget_flags |= engine_view.store.record(Instant::now());
                widget_flags.store_modified = true;

                EventResult {
                    handled: true,
                    propagate: EventPropagation::Stop,
                    progress: PenProgress::Finished,
                }
            }
            (
                BrushState::Drawing {
                    path_builder,
                    current_stroke_key,
                    hold_anchor,
                    hold_snap,
                    ..
                },
                pen_event,
            ) => {
                if let HoldSnapState::Snapped {
                    control,
                    indicator_pos,
                    snapped_to_existing,
                    freehand_backup,
                } = hold_snap
                {
                    match pen_event {
                        PenEvent::Up { .. } | PenEvent::Proximity { .. } => {
                            engine_view
                                .store
                                .update_geometry_for_stroke(*current_stroke_key);
                            engine_view.store.regenerate_rendering_for_stroke_threaded(
                                engine_view.tasks_tx.clone(),
                                *current_stroke_key,
                                engine_view.camera.viewport(),
                                engine_view.camera.image_scale(),
                            );
                            widget_flags |= engine_view
                                .document
                                .resize_autoexpand(engine_view.store, engine_view.camera);

                            self.state = BrushState::Idle;

                            widget_flags |= engine_view.store.record(Instant::now());
                            widget_flags.store_modified = true;
                            widget_flags.redraw = true;

                            EventResult {
                                handled: true,
                                propagate: EventPropagation::Stop,
                                progress: PenProgress::Finished,
                            }
                        }
                        PenEvent::KeyPressed {
                            keyboard_key: KeyboardKey::Escape,
                            ..
                        } => {
                            if let Some(backup) = freehand_backup.take()
                                && let Some(stroke) =
                                    engine_view.store.get_stroke_mut(*current_stroke_key)
                            {
                                *stroke = backup;
                                engine_view
                                    .store
                                    .update_geometry_for_stroke(*current_stroke_key);
                                engine_view.store.regenerate_rendering_for_stroke_threaded(
                                    engine_view.tasks_tx.clone(),
                                    *current_stroke_key,
                                    engine_view.camera.viewport(),
                                    engine_view.camera.image_scale(),
                                );
                                widget_flags |= engine_view
                                    .document
                                    .resize_autoexpand(engine_view.store, engine_view.camera);
                            }

                            self.state = BrushState::Idle;
                            widget_flags |= engine_view.store.record(Instant::now());
                            widget_flags.store_modified = true;
                            widget_flags.redraw = true;

                            EventResult {
                                handled: true,
                                propagate: EventPropagation::Stop,
                                progress: PenProgress::Finished,
                            }
                        }
                        PenEvent::Down { element, .. } => {
                            let snap_radius = Self::EXISTING_SNAP_RADIUS
                                / engine_view.camera.total_zoom().max(0.1);
                            match control {
                                SnappedShapeControl::Line => {
                                    let snap_target = crate::snap::find_snap_point(
                                        engine_view.store,
                                        Some(*current_stroke_key),
                                        element.pos,
                                        snap_radius,
                                    );
                                    if let Some(Stroke::ShapeStroke(shapestroke)) =
                                        engine_view.store.get_stroke_mut(*current_stroke_key)
                                    {
                                        let endpoints = match &mut shapestroke.shape {
                                            rnote_compose::Shape::Line(line) => {
                                                Some((line.start, &mut line.end))
                                            }
                                            rnote_compose::Shape::Arrow(arrow) => {
                                                Some((arrow.start, &mut arrow.tip))
                                            }
                                            _ => None,
                                        };
                                        if let Some((start, end_mut)) = endpoints {
                                            if let Some(target) = snap_target {
                                                *end_mut = target.pos;
                                                *indicator_pos = Some(target.pos);
                                                *snapped_to_existing = true;
                                            } else {
                                                let delta = element.pos - start;
                                                let len = delta.length();
                                                if len > 1e-3 {
                                                    let raw_angle = delta.y.atan2(delta.x);
                                                    let angle = rnote_compose::shapes::fitting::snap_angle_15deg(raw_angle);
                                                    let aimed_end = start
                                                        + Vector2::new(angle.cos(), angle.sin())
                                                            * len;
                                                    *end_mut = aimed_end;
                                                    *indicator_pos = Some(aimed_end);
                                                    *snapped_to_existing = false;
                                                }
                                            }
                                        }
                                    }
                                }
                                SnappedShapeControl::ClosedShape {
                                    center,
                                    initial_dist,
                                    initial_angle,
                                    base_shape,
                                } => {
                                    let delta = element.pos - *center;
                                    let dist = delta.length();
                                    let scale = (dist / (*initial_dist).max(1.0)).clamp(0.2, 4.0);
                                    let raw_rot = if dist > 8.0 {
                                        delta.y.atan2(delta.x) - *initial_angle
                                    } else {
                                        0.0
                                    };
                                    let rot =
                                        rnote_compose::shapes::fitting::snap_angle_15deg(raw_rot);
                                    if let Some(Stroke::ShapeStroke(shapestroke)) =
                                        engine_view.store.get_stroke_mut(*current_stroke_key)
                                    {
                                        use rnote_compose::Transformable;
                                        let mut updated =
                                            scale_shape_around_center(base_shape, *center, scale);
                                        if rot.abs() > 1e-6 {
                                            updated.rotate(rot, *center);
                                        }
                                        shapestroke.shape = updated;
                                        *indicator_pos = Some(element.pos);
                                        *snapped_to_existing = false;
                                    }
                                }
                                SnappedShapeControl::Arc => {
                                    return (
                                        EventResult {
                                            handled: true,
                                            propagate: EventPropagation::Stop,
                                            progress: PenProgress::InProgress,
                                        },
                                        widget_flags,
                                    );
                                }
                            }
                            engine_view
                                .store
                                .update_geometry_for_stroke(*current_stroke_key);
                            engine_view.store.regenerate_rendering_for_stroke_threaded(
                                engine_view.tasks_tx.clone(),
                                *current_stroke_key,
                                engine_view.camera.viewport(),
                                engine_view.camera.image_scale(),
                            );
                            widget_flags.redraw = true;
                            EventResult {
                                handled: true,
                                propagate: EventPropagation::Stop,
                                progress: PenProgress::InProgress,
                            }
                        }
                        _ => EventResult {
                            handled: true,
                            propagate: EventPropagation::Stop,
                            progress: PenProgress::InProgress,
                        },
                    }
                } else {
                    // Movement while drawing arrives as repeated `PenEvent::Down`. Any
                    // significant movement restarts the hold timer and re-arms the snap.
                    if let PenEvent::Down { element, .. } = &pen_event {
                        let threshold =
                            Self::HOLD_MOVE_THRESHOLD / engine_view.camera.total_zoom().max(0.1);
                        if (element.pos - *hold_anchor).length() > threshold {
                            *hold_anchor = element.pos;
                            *hold_snap = HoldSnapState::Armed { last_movement: now };
                            if !engine_view.animation.frame_in_flight() {
                                let _ = engine_view.animation.claim_frame_silent();
                            }
                        }
                    }

                    let builder_result =
                        path_builder.handle_event(pen_event, now, Constraints::default());
                    let handled = builder_result.handled;
                    let propagate = builder_result.propagate;

                    let progress = match builder_result.progress {
                        BuilderProgress::InProgress => {
                            #[cfg(feature = "ui")]
                            {
                                if engine_view.config.pens_config.brush_config.style
                                    != BrushStyle::Marker
                                {
                                    trigger_brush_sound(engine_view);
                                }
                            }

                            PenProgress::InProgress
                        }
                        BuilderProgress::EmitContinue(segments) => {
                            #[cfg(feature = "ui")]
                            {
                                if engine_view.config.pens_config.brush_config.style
                                    != BrushStyle::Marker
                                {
                                    trigger_brush_sound(engine_view);
                                }
                            }

                            let n_segments = segments.len();

                            if n_segments != 0 {
                                if let Some(Stroke::BrushStroke(brushstroke)) =
                                    engine_view.store.get_stroke_mut(*current_stroke_key)
                                {
                                    brushstroke.extend_w_segments(segments);
                                    widget_flags.store_modified = true;
                                }

                                engine_view.store.append_rendering_last_segments(
                                    engine_view.tasks_tx.clone(),
                                    *current_stroke_key,
                                    n_segments,
                                    engine_view.camera.viewport(),
                                    engine_view.camera.image_scale(),
                                );
                            }

                            PenProgress::InProgress
                        }
                        BuilderProgress::Finished(segments) => {
                            let n_segments = segments.len();

                            if n_segments != 0 {
                                if let Some(Stroke::BrushStroke(brushstroke)) =
                                    engine_view.store.get_stroke_mut(*current_stroke_key)
                                {
                                    brushstroke.extend_w_segments(segments);
                                    widget_flags.store_modified = true;
                                }

                                engine_view.store.append_rendering_last_segments(
                                    engine_view.tasks_tx.clone(),
                                    *current_stroke_key,
                                    n_segments,
                                    engine_view.camera.viewport(),
                                    engine_view.camera.image_scale(),
                                );
                            }

                            if let Some(Stroke::BrushStroke(brushstroke)) =
                                engine_view.store.get_stroke_mut(*current_stroke_key)
                            {
                                brushstroke.style = engine_view
                                    .config
                                    .pens_config
                                    .brush_config
                                    .style_for_current_options();
                            }

                            // Finish up the last stroke
                            engine_view
                                .store
                                .update_geometry_for_stroke(*current_stroke_key);
                            engine_view.store.regenerate_rendering_for_stroke_threaded(
                                engine_view.tasks_tx.clone(),
                                *current_stroke_key,
                                engine_view.camera.viewport(),
                                engine_view.camera.image_scale(),
                            );
                            widget_flags |= engine_view
                                .document
                                .resize_autoexpand(engine_view.store, engine_view.camera);

                            self.state = BrushState::Idle;

                            widget_flags |= engine_view.store.record(Instant::now());
                            widget_flags.store_modified = true;

                            PenProgress::Finished
                        }
                    };

                    EventResult {
                        handled,
                        propagate,
                        progress,
                    }
                }
            }
        };

        (event_result, widget_flags)
    }

    fn handle_animation_frame(&mut self, engine_view: &mut EngineViewMut) {
        self.handle_animation_frame_at(engine_view, Instant::now());
    }
}

impl Brush {
    fn handle_animation_frame_at(&mut self, engine_view: &mut EngineViewMut, now: Instant) {
        let BrushState::Drawing {
            path_builder,
            current_stroke_key,
            hold_anchor,
            hold_snap,
            ..
        } = &mut self.state
        else {
            return;
        };

        let last_movement = match *hold_snap {
            HoldSnapState::Armed { last_movement } => last_movement,
            HoldSnapState::Checked | HoldSnapState::Snapped { .. } => return,
        };

        // Keep the tick callback running silently while the pen is held still.
        if now.duration_since(last_movement) < Self::HOLD_DURATION {
            if !engine_view.animation.frame_in_flight() {
                let _ = engine_view.animation.claim_frame_silent();
            }
            return;
        }

        let current_stroke_key = *current_stroke_key;
        let Some(Stroke::BrushStroke(brushstroke)) =
            engine_view.store.get_stroke_ref(current_stroke_key)
        else {
            *hold_snap = HoldSnapState::Checked;
            return;
        };

        let mut points: Vec<Vector2> = Vec::new();
        for element in brushstroke.path.to_kurbo_flattened(0.5).elements() {
            match element {
                kurbo::PathEl::MoveTo(point) | kurbo::PathEl::LineTo(point) => {
                    points.push(Vector2::new(point.x, point.y));
                }
                kurbo::PathEl::QuadTo(_, point) | kurbo::PathEl::CurveTo(_, _, point) => {
                    points.push(Vector2::new(point.x, point.y));
                }
                kurbo::PathEl::ClosePath => {}
            }
        }
        // Include any uncommitted/smoothed tail still buffered in the path builder.
        points.extend(path_builder.buffered_points());

        let Some(fitted_shape) = fit_shape(&points) else {
            // Keep `Checked` (not `Snapped`) so the brush preview continues rendering.
            *hold_snap = HoldSnapState::Checked;
            return;
        };

        let real_style = engine_view
            .config
            .pens_config
            .brush_config
            .style_for_current_options();
        let buffered_tail = path_builder.buffered_points();
        if let Some(Stroke::BrushStroke(brushstroke)) =
            engine_view.store.get_stroke_mut(current_stroke_key)
        {
            if !buffered_tail.is_empty() {
                let tail_segments: Vec<Segment> = buffered_tail
                    .into_iter()
                    .map(|pos| Segment::LineTo {
                        end: Element::new(pos, Element::PRESSURE_DEFAULT),
                    })
                    .collect();
                brushstroke.extend_w_segments(tail_segments);
            }
            brushstroke.style = real_style.clone();
        }
        engine_view
            .store
            .update_geometry_for_stroke(current_stroke_key);
        let freehand_backup = engine_view.store.get_stroke_ref(current_stroke_key).cloned();

        // Record the complete freehand stroke first so Ctrl+Z reverts cleanly before deleting.
        let _ = engine_view.store.record(now);

        let snap_radius = Self::EXISTING_SNAP_RADIUS / engine_view.camera.total_zoom().max(0.1);
        let (shape, existing_snap_pos) = crate::snap::snap_shape_to_store(
            engine_view.store,
            Some(current_stroke_key),
            fitted_shape,
            snap_radius,
        );

        let (control, indicator_pos) = match &shape {
            rnote_compose::Shape::Line(line) => (
                SnappedShapeControl::Line,
                Some(existing_snap_pos.unwrap_or(line.end)),
            ),
            rnote_compose::Shape::Arrow(arrow) => (
                SnappedShapeControl::Line,
                Some(existing_snap_pos.unwrap_or(arrow.tip)),
            ),
            rnote_compose::Shape::Rectangle(rect) => {
                let center = rect.affine.translation;
                let delta = *hold_anchor - center;
                let dist = delta.length().max(8.0);
                let initial_angle = delta.y.atan2(delta.x);
                (
                    SnappedShapeControl::ClosedShape {
                        center,
                        initial_dist: dist,
                        initial_angle,
                        base_shape: shape.clone(),
                    },
                    Some(*hold_anchor),
                )
            }
            rnote_compose::Shape::Ellipse(ellipse) => {
                let center = ellipse.affine.translation;
                let delta = *hold_anchor - center;
                let dist = delta.length().max(8.0);
                let initial_angle = delta.y.atan2(delta.x);
                (
                    SnappedShapeControl::ClosedShape {
                        center,
                        initial_dist: dist,
                        initial_angle,
                        base_shape: shape.clone(),
                    },
                    Some(*hold_anchor),
                )
            }
            rnote_compose::Shape::Polygon(poly) => {
                let count = (poly.path.len() + 1) as f64;
                let sum = poly.start + poly.path.iter().copied().sum::<Vector2>();
                let center = sum / count;
                let delta = *hold_anchor - center;
                let dist = delta.length().max(8.0);
                let initial_angle = delta.y.atan2(delta.x);
                (
                    SnappedShapeControl::ClosedShape {
                        center,
                        initial_dist: dist,
                        initial_angle,
                        base_shape: shape.clone(),
                    },
                    Some(*hold_anchor),
                )
            }
            _ => (SnappedShapeControl::Arc, existing_snap_pos),
        };

        *hold_snap = HoldSnapState::Snapped {
            control,
            indicator_pos,
            snapped_to_existing: existing_snap_pos.is_some(),
            freehand_backup,
        };
        engine_view.animation.request_redraw();

        let mut style = real_style;
        // Shapes are not implemented for the textured style, use a smooth style
        // with the same width and color instead.
        if let Style::Textured(options) = &style {
            let mut smooth = SmoothOptions::default();
            smooth.stroke_width = options.stroke_width;
            smooth.stroke_color = options.stroke_color;
            smooth.fill_color = None;
            style = Style::Smooth(smooth);
        }

        if let Some(stroke) = engine_view.store.get_stroke_mut(current_stroke_key) {
            *stroke = Stroke::ShapeStroke(ShapeStroke::new(shape, style));
        }

        engine_view
            .store
            .update_geometry_for_stroke(current_stroke_key);
        engine_view.store.regenerate_rendering_for_stroke_threaded(
            engine_view.tasks_tx.clone(),
            current_stroke_key,
            engine_view.camera.viewport(),
            engine_view.camera.image_scale(),
        );
        let _ = engine_view
            .document
            .resize_autoexpand(engine_view.store, engine_view.camera);
    }
}

impl DrawableOnDoc for Brush {
    fn bounds_on_doc(&self, engine_view: &EngineView) -> Option<Aabb> {
        let style = engine_view
            .config
            .pens_config
            .brush_config
            .style_for_current_options();

        match &self.state {
            BrushState::Idle => None,
            BrushState::Drawing {
                path_builder,
                hold_snap,
                ..
            } => match hold_snap {
                HoldSnapState::Snapped {
                    indicator_pos: Some(pos),
                    ..
                } => {
                    let r = 14.0 / engine_view.camera.total_zoom().max(0.1);
                    Some(Aabb::from_half_extents(*pos, Vector2::splat(r)))
                }
                HoldSnapState::Snapped {
                    indicator_pos: None,
                    ..
                } => None,
                _ => path_builder.bounds(&style, engine_view.camera.total_zoom()),
            },
        }
    }

    fn draw_on_doc(
        &self,
        cx: &mut piet_cairo::CairoRenderContext,
        engine_view: &EngineView,
    ) -> anyhow::Result<()> {
        cx.save().map_err(|e| anyhow::anyhow!("{e:?}"))?;

        match &self.state {
            BrushState::Idle => {}
            BrushState::Drawing {
                path_builder,
                preview_style,
                hold_snap,
                ..
            } => {
                if let HoldSnapState::Snapped {
                    indicator_pos,
                    snapped_to_existing,
                    ..
                } = hold_snap
                {
                    if let Some(pos) = indicator_pos {
                        let zoom = engine_view.camera.total_zoom().max(0.1);
                        let radius = 6.0 / zoom;
                        let accent = piet::Color::rgba8(53, 132, 228, 220);
                        let ring = kurbo::Circle::new((pos.x, pos.y), radius);
                        cx.stroke(ring, &accent, 2.0 / zoom);
                        if *snapped_to_existing {
                            let halo = kurbo::Circle::new((pos.x, pos.y), radius * 1.8);
                            let halo_color = piet::Color::rgba8(53, 132, 228, 110);
                            cx.stroke(halo, &halo_color, 1.5 / zoom);
                        }
                    }
                    cx.restore().map_err(|e| anyhow::anyhow!("{e:?}"))?;
                    return Ok(());
                }
                match engine_view.config.pens_config.brush_config.style {
                    BrushStyle::Marker => {
                        // Don't draw the marker, as the pen would render on top of other strokes, while the stroke itself would render underneath them.
                    }
                    BrushStyle::Solid | BrushStyle::Textured => {
                        path_builder.draw_styled(
                            cx,
                            preview_style,
                            engine_view.camera.total_zoom(),
                        );
                    }
                }
            }
        }

        cx.restore().map_err(|e| anyhow::anyhow!("{e:?}"))?;
        Ok(())
    }
}

impl Brush {
    const INPUT_OVERSHOOT: f64 = 30.0;
    /// How long the pen has to be held still at the end of a stroke for it to
    /// snap to a clean shape.
    const HOLD_DURATION: Duration = Duration::from_millis(600);
    /// Movement (in document units at zoom 1) that cancels the hold detection.
    const HOLD_MOVE_THRESHOLD: f64 = 3.0;
    /// Snap radius (in document units at zoom 1) for snapping to existing shape points.
    const EXISTING_SNAP_RADIUS: f64 = 16.0;

    fn get_preview_style(engine_view: &EngineView) -> Style {
        let mut style = engine_view
            .config
            .pens_config
            .brush_config
            .style_for_current_options();

        if let Some(mut stroke_color) = style.stroke_color() {
            stroke_color.a = 1.0;
            style.set_stroke_color(stroke_color);
        }

        style
    }
}

fn scale_shape_around_center(
    base_shape: &rnote_compose::Shape,
    center: Vector2,
    scale: f64,
) -> rnote_compose::Shape {
    let mut scaled = base_shape.clone();
    match &mut scaled {
        rnote_compose::Shape::Rectangle(rect) => {
            rect.cuboid.half_extents *= scale;
        }
        rnote_compose::Shape::Ellipse(ellipse) => {
            ellipse.radii *= scale;
        }
        rnote_compose::Shape::Polygon(poly) => {
            poly.start = center + (poly.start - center) * scale;
            for pt in &mut poly.path {
                *pt = center + (*pt - center) * scale;
            }
        }
        _ => {}
    }
    scaled
}

#[cfg(feature = "ui")]
fn play_marker_sound(engine_view: &mut EngineViewMut) {
    if let Some(audioplayer) = engine_view.audioplayer {
        audioplayer.play_random_marker_sound();
    }
}

#[cfg(feature = "ui")]
fn trigger_brush_sound(engine_view: &mut EngineViewMut) {
    if let Some(audioplayer) = engine_view.audioplayer.as_mut() {
        audioplayer.trigger_random_brush_sound();
    }
}

fn new_builder(
    builder_type: PenPathBuilderType,
    element: Element,
    now: Instant,
) -> Box<dyn Buildable<Emit = Segment>> {
    match builder_type {
        PenPathBuilderType::Simple => Box::new(PenPathSimpleBuilder::start(element, now)),
        PenPathBuilderType::Curved => Box::new(PenPathCurvedBuilder::start(element, now)),
        PenPathBuilderType::Modeled => Box::new(PenPathModeledBuilder::start(element, now)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn snaps_held_line_stroke_to_shape() {
        let mut engine = crate::Engine::default();
        let now = Instant::now();
        let start = Vector2::new(200.0, 200.0);
        let end = Vector2::new(600.0, 280.0);
        let steps = 60;

        for index in 0..=steps {
            let t = index as f64 / steps as f64;
            let mut pos = start + (end - start) * t;
            // Small hand-drawn jitter so the fitting has something to correct.
            pos += Vector2::new(
                (index as f64 * 1.3).sin() * 2.0,
                (index as f64 * 0.9).cos() * 2.0,
            );
            let event = PenEvent::Down {
                element: Element::new(pos, 0.5),
                modifier_keys: HashSet::new(),
            };
            let event_now = now + Duration::from_millis(index as u64);
            let _ = engine.handle_pen_event(event, None, event_now);
        }

        std::thread::sleep(HOLD_WAIT);
        engine.handle_animation_frame();

        let keys = engine.store.stroke_keys_unordered();
        assert_eq!(keys.len(), 1);
        let stroke = engine.store.get_stroke_ref(keys[0]).expect("stroke");
        assert!(
            matches!(stroke, Stroke::ShapeStroke(_)),
            "stroke was not snapped: {stroke:?}"
        );

        // Moving the pen after snapping and lifting must preserve the ShapeStroke.
        let move_after_snap = PenEvent::Down {
            element: Element::new(end + Vector2::new(20.0, 20.0), 0.5),
            modifier_keys: HashSet::new(),
        };
        let _ = engine.handle_pen_event(
            move_after_snap,
            None,
            now + HOLD_WAIT + Duration::from_millis(70),
        );
        let up_event = PenEvent::Up {
            element: Element::new(end + Vector2::new(20.0, 20.0), 0.5),
            modifier_keys: HashSet::new(),
        };
        let (res, _) =
            engine.handle_pen_event(up_event, None, now + HOLD_WAIT + Duration::from_millis(80));
        assert!(matches!(res, EventPropagation::Stop));
        let stroke = engine.store.get_stroke_ref(keys[0]).expect("stroke");
        assert!(
            matches!(stroke, Stroke::ShapeStroke(_)),
            "ShapeStroke was corrupted after post-snap movement: {stroke:?}"
        );
    }

    #[test]
    fn hold_snap_escape_reverts_to_freehand_and_proximity_commits() {
        use rnote_compose::penevent::KeyboardKey;

        let draw_and_snap = |engine: &mut crate::Engine| -> (Instant, StrokeKey) {
            let now = Instant::now();
            let start = Vector2::new(200.0, 200.0);
            let end = Vector2::new(500.0, 220.0);
            for index in 0..=40 {
                let t = index as f64 / 40.0;
                let pos = start + (end - start) * t;
                let _ = engine.handle_pen_event(
                    PenEvent::Down {
                        element: Element::new(pos, 0.5),
                        modifier_keys: HashSet::new(),
                    },
                    None,
                    now + Duration::from_millis(index as u64),
                );
            }
            std::thread::sleep(HOLD_WAIT);
            engine.handle_animation_frame();
            let key = engine.store.stroke_keys_unordered()[0];
            assert!(matches!(
                engine.store.get_stroke_ref(key),
                Some(Stroke::ShapeStroke(_))
            ));
            (now, key)
        };

        // Escape while snapped reverts back to the freehand BrushStroke.
        let mut engine_esc = crate::Engine::default();
        let (now, key) = draw_and_snap(&mut engine_esc);
        let (prop, _) = engine_esc.handle_pen_event(
            PenEvent::KeyPressed {
                keyboard_key: KeyboardKey::Escape,
                modifier_keys: HashSet::new(),
            },
            None,
            now + HOLD_WAIT + Duration::from_millis(50),
        );
        assert!(matches!(prop, EventPropagation::Stop));
        assert!(matches!(
            engine_esc.store.get_stroke_ref(key),
            Some(Stroke::BrushStroke(_))
        ));

        // Proximity while snapped commits the ShapeStroke cleanly.
        let mut engine_prox = crate::Engine::default();
        let (now, key) = draw_and_snap(&mut engine_prox);
        let (prop, _) = engine_prox.handle_pen_event(
            PenEvent::Proximity {
                element: Element::new(Vector2::new(500.0, 220.0), 0.5),
                modifier_keys: HashSet::new(),
            },
            None,
            now + HOLD_WAIT + Duration::from_millis(50),
        );
        assert!(matches!(prop, EventPropagation::Stop));
        assert!(matches!(
            engine_prox.store.get_stroke_ref(key),
            Some(Stroke::ShapeStroke(_))
        ));
    }

    const HOLD_WAIT: Duration = Duration::from_millis(700);
}
