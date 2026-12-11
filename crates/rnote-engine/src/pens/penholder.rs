// Imports
use super::penmode::PenModeState;
use super::shortcuts::ShortcutMode;
use super::{
    Brush, Eraser, Pen, PenBehaviour, PenMode, PenStyle, Selector, Shaper, Tools, Typewriter,
};
use crate::DrawableOnDoc;
use crate::camera::NudgeDirection;
use crate::engine::{EngineView, EngineViewMut};
use crate::pens::shortcuts::ShortcutAction;
use crate::widgetflags::WidgetFlags;
use futures::channel::oneshot;
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use piet::RenderContext;
use rnote_compose::eventresult::EventPropagation;
use rnote_compose::penevent::{KeyboardKey, ModifierKey, PenEvent, PenProgress, ShortcutKey};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename = "backlog_policy")]
pub enum BacklogPolicy {
    #[serde(rename = "no_limit")]
    NoLimit,
    #[serde(rename = "limit")]
    Limit(Duration),
    #[serde(rename = "disable")]
    Disable,
}

/// The Penholder holds the pens and related state and handles pen events.
#[derive(Debug, Serialize, Deserialize)]
#[serde(default, rename = "penholder")]
pub struct PenHolder {
    #[serde(rename = "pen_mode_state")]
    pen_mode_state: PenModeState,
    /// The policy for the retrieval of input event backlogs.
    #[serde(rename = "backlog_policy")]
    backlog_policy: BacklogPolicy,
    #[serde(skip)]
    current_pen: Pen,
    #[serde(skip)]
    progress: PenProgress,
    #[serde(skip)]
    toggle_pen_style: Option<PenStyle>,
    #[serde(skip)]
    prev_shortcut_key: Option<ShortcutKey>,
    /// The shortcut key that armed the currently active temporary style override.
    #[serde(skip)]
    held_temporary_shortcut_key: Option<ShortcutKey>,
}

impl Default for PenHolder {
    fn default() -> Self {
        Self {
            pen_mode_state: PenModeState::default(),
            backlog_policy: BacklogPolicy::NoLimit,

            current_pen: Pen::default(),
            progress: PenProgress::Idle,
            toggle_pen_style: None,
            prev_shortcut_key: None,
            held_temporary_shortcut_key: None,
        }
    }
}

impl PenHolder {
    /// Get the current pen mode state.
    pub fn pen_mode_state(&self) -> PenModeState {
        self.pen_mode_state.clone()
    }

    /// Replace the pen mode state.
    pub fn set_pen_mode_state(&mut self, pen_mode_state: PenModeState) {
        self.pen_mode_state = pen_mode_state;
    }

    pub fn backlog_policy(&self) -> BacklogPolicy {
        self.backlog_policy
    }

    /// Get the style without the temporary override.
    pub fn current_pen_style(&self, engine_view: &EngineView) -> PenStyle {
        self.pen_mode_state.style(&engine_view.config.pens_config)
    }

    /// Get the current style, or the override if it is set.
    pub fn current_pen_style_w_override(&self, engine_view: &EngineView) -> PenStyle {
        self.pen_mode_state
            .current_style_w_override(&engine_view.config.pens_config)
    }

    /// The current pen progress.
    pub fn current_pen_progress(&self) -> PenProgress {
        self.progress
    }

    /// Whether the currently selected pen is handling text input.
    pub fn is_handling_text_input(&self) -> bool {
        match &self.current_pen {
            Pen::Typewriter(t) => t.is_handling_text_input(),
            _ => false,
        }
    }

    pub fn current_pen_ref(&mut self) -> &Pen {
        &self.current_pen
    }

    pub fn current_pen_mut(&mut self) -> &mut Pen {
        &mut self.current_pen
    }

    /// Change the pen style.
    pub fn change_style(
        &mut self,
        new_style: PenStyle,
        engine_view: &mut EngineViewMut,
    ) -> WidgetFlags {
        let widget_flags = self.change_style_int(new_style, engine_view);
        // When the style is changed externally, the toggle mode / internal states are reset
        self.toggle_pen_style = None;
        self.prev_shortcut_key = None;

        widget_flags
    }

    /// Change the style override.
    pub fn change_style_override(
        &mut self,
        new_style_override: Option<PenStyle>,
        engine_view: &mut EngineViewMut,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();

        if self.pen_mode_state.style_override() != new_style_override {
            // Deselecting when changing the style override
            let all_strokes = engine_view.store.selection_keys_as_rendered();
            engine_view.store.set_selected_keys(&all_strokes, false);

            self.pen_mode_state.set_style_override(new_style_override);
            widget_flags |= self.reinstall_pen_current_style(engine_view);
            widget_flags.refresh_ui = true;
        }

        widget_flags
    }

    /// Change the pen mode (pen, eraser, etc.).
    ///
    /// Relevant for stylus input.
    pub fn change_pen_mode(
        &mut self,
        new_pen_mode: PenMode,
        engine_view: &mut EngineViewMut,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();

        if self.pen_mode_state.pen_mode() != new_pen_mode {
            self.pen_mode_state.set_pen_mode(new_pen_mode);
            widget_flags |= self.reinstall_pen_current_style(engine_view);
            widget_flags.refresh_ui = true;
        }

        widget_flags
    }

    pub fn current_pen_update_state(&mut self, engine_view: &mut EngineViewMut) -> WidgetFlags {
        self.current_pen.update_state(engine_view)
    }

    /// Reinstall the pen for the current style.
    pub fn reinstall_pen_current_style(&mut self, engine_view: &mut EngineViewMut) -> WidgetFlags {
        // first cancel the current pen
        let (_, mut widget_flags) =
            self.current_pen
                .handle_event(PenEvent::Cancel, Instant::now(), engine_view);

        // then reinstall a new pen instance
        let mut new_pen = new_pen(self.current_pen_style_w_override(&engine_view.as_im()));
        widget_flags |= new_pen.init(&engine_view.as_im()) | new_pen.update_state(engine_view);
        self.current_pen = new_pen;
        widget_flags |= self.handle_changed_pen_style(engine_view);
        self.progress = PenProgress::Idle;

        // Report the current text input state.
        widget_flags.enable_text_input = Some(self.is_handling_text_input());

        widget_flags
    }

    pub fn deinit_current_pen(&mut self) -> WidgetFlags {
        self.current_pen_mut().deinit()
    }

    /// Handle a pen event.
    pub fn handle_pen_event(
        &mut self,
        event: PenEvent,
        pen_mode: Option<PenMode>,
        now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventPropagation, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();

        if let Some(pen_mode) = pen_mode {
            widget_flags |= self.change_pen_mode(pen_mode, engine_view);
        }

        // Handle the event with the current pen
        let (mut event_result, wf) = self
            .current_pen
            .handle_event(event.clone(), now, engine_view);
        widget_flags |= wf | self.handle_pen_progress(event_result.progress, engine_view);

        if !event_result.handled {
            let (propagate, wf) = self.handle_pen_event_global(event, now, engine_view);
            event_result.propagate |= propagate;
            widget_flags |= wf;
        }

        // Report the current text input state.
        widget_flags.enable_text_input = Some(self.is_handling_text_input());

        // Always redraw after handling a pen event.
        //
        // This is also needed because pens might have claimed/requested an animation frame.
        widget_flags.redraw = true;

        (event_result.propagate, widget_flags)
    }

    /// Handle a requested animation frame.
    ///
    /// Can request another frame using `EngineViewMut#animation.claim_frame()`.
    pub fn handle_animation_frame(&mut self, engine_view: &mut EngineViewMut) {
        self.current_pen.handle_animation_frame(engine_view);
    }

    /// Insert text using the current pen, if possible.
    pub fn insert_text(
        &mut self,
        text: String,
        preferred_pos: Option<Vector2>,
        engine_view: &mut EngineViewMut,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();

        if let Pen::Typewriter(t) = &mut self.current_pen {
            widget_flags |= t.insert_text(text, preferred_pos, engine_view);
        }

        // Report the current text input state.
        widget_flags.enable_text_input = Some(self.is_handling_text_input());

        widget_flags
    }

    /// Handle a pressed shortcut key.
    pub fn handle_pressed_shortcut_key(
        &mut self,
        shortcut_key: ShortcutKey,
        _now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventPropagation, WidgetFlags) {
        let mut widget_flags = WidgetFlags::default();
        let mut propagate = EventPropagation::Proceed;

        if let Some(action) = engine_view
            .config
            .pens_config
            .get_shortcut_action(shortcut_key)
        {
            match action {
                ShortcutAction::ChangePenStyle { style, mode } => match mode {
                    ShortcutMode::Temporary => {
                        self.held_temporary_shortcut_key = Some(shortcut_key);
                        widget_flags |= self.change_style_override(Some(style), engine_view);
                    }
                    ShortcutMode::Permanent => {
                        self.toggle_pen_style = None;
                        widget_flags |= self.change_style_int(style, engine_view);
                    }
                    ShortcutMode::Toggle => {
                        if let Some(toggle_pen_style) = self.toggle_pen_style {
                            // if the previous key was different, but also in toggle mode,
                            // we switch to the new style instead of toggling back
                            if self
                                .prev_shortcut_key
                                .map(|k| k != shortcut_key)
                                .unwrap_or(true)
                            {
                                widget_flags |= self.change_style_int(style, engine_view);
                            } else {
                                self.toggle_pen_style = None;
                                widget_flags |=
                                    self.change_style_int(toggle_pen_style, engine_view);
                            }
                        } else {
                            self.toggle_pen_style =
                                Some(self.current_pen_style(&engine_view.as_im()));
                            widget_flags |= self.change_style_int(style, engine_view);
                        }
                    }
                    ShortcutMode::Disabled => {}
                },
            }

            propagate = EventPropagation::Stop;
        }

        self.prev_shortcut_key = Some(shortcut_key);
        widget_flags.redraw = true;

        (propagate, widget_flags)
    }

    /// Handle a released shortcut key.
    ///
    /// Ends a still active temporary style override, which was armed by the released shortcut.
    ///
    /// `shortcut_key` is `None` when the released key was not a registered shortcut, e.g. the
    /// modifier keys that are released after a keyboard shortcut.
    pub fn handle_released_shortcut_key(
        &mut self,
        shortcut_key: Option<ShortcutKey>,
        engine_view: &mut EngineViewMut,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();

        // Only end overrides that were armed by this shortcut, so that e.g. releasing an
        // unrelated keyboard key does not end a temporary override of a still held button.
        let release = match (shortcut_key, self.held_temporary_shortcut_key) {
            (Some(key), Some(held_key)) => key == held_key,
            // An unregistered key release can only come from the keyboard, so it can only end
            // overrides that were armed by a keyboard shortcut.
            (None, Some(held_key)) => matches!(held_key, ShortcutKey::KeyboardCtrlSpace),
            _ => false,
        };

        if release {
            self.held_temporary_shortcut_key = None;

            // If the overriding pen is still in progress, e.g. the selector holds a selection that
            // was made while the shortcut was held, or a stroke is still being drawn, ending the
            // override now would cancel it. In that case the override is taken once the pen has
            // finished (see `handle_pen_progress()`).
            if self.progress != PenProgress::InProgress {
                widget_flags |= self.change_style_override(None, engine_view);
            }
        }

        widget_flags
    }

    /// Fetch clipboard content from the current pen.
    #[allow(clippy::type_complexity)]
    pub fn fetch_clipboard_content(
        &self,
        engine_view: &EngineView,
    ) -> oneshot::Receiver<anyhow::Result<(Vec<(Vec<u8>, String)>, WidgetFlags)>> {
        self.current_pen.fetch_clipboard_content(engine_view)
    }

    /// Cut clipboard content from the current pen.
    #[allow(clippy::type_complexity)]
    pub fn cut_clipboard_content(
        &mut self,
        engine_view: &mut EngineViewMut,
    ) -> oneshot::Receiver<anyhow::Result<(Vec<(Vec<u8>, String)>, WidgetFlags)>> {
        self.current_pen.cut_clipboard_content(engine_view)
    }

    /// Internal method for changing the pen style, without some of the side effects that are happening in the public
    /// method.
    fn change_style_int(
        &mut self,
        new_style: PenStyle,
        engine_view: &mut EngineViewMut,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();

        if self.pen_mode_state.style(&engine_view.config.pens_config) != new_style {
            // Deselecting when changing the style
            let all_strokes = engine_view.store.selection_keys_as_rendered();
            engine_view.store.set_selected_keys(&all_strokes, false);

            self.pen_mode_state
                .set_style(&mut engine_view.config.pens_config, new_style);
            widget_flags |= self.reinstall_pen_current_style(engine_view);
            widget_flags.refresh_ui = true;
        }

        widget_flags
    }

    /// Handles the pen event in the global scope if the current pen has not handled it.
    ///
    /// Used to implement things like nudging the view, react to pressed buttons that weren't handled by th pen, ..
    fn handle_pen_event_global(
        &mut self,
        event: PenEvent,
        _now: Instant,
        engine_view: &mut EngineViewMut,
    ) -> (EventPropagation, WidgetFlags) {
        const MOVE_VIEW_FACTOR: f64 = 0.33;
        let mut widget_flags = WidgetFlags::default();

        let propagate = match event {
            PenEvent::Down { .. }
            | PenEvent::Up { .. }
            | PenEvent::Proximity { .. }
            | PenEvent::Text { .. }
            | PenEvent::Cancel => EventPropagation::Proceed,
            PenEvent::KeyPressed {
                keyboard_key,
                modifier_keys,
            } => match keyboard_key {
                KeyboardKey::NavUp => {
                    let nudge_amount = if modifier_keys.contains(&ModifierKey::KeyboardCtrl) {
                        engine_view.camera.size()[1]
                    } else {
                        engine_view.camera.size()[1] * MOVE_VIEW_FACTOR
                    };
                    widget_flags |= engine_view.camera.nudge_by(
                        nudge_amount,
                        NudgeDirection::North,
                        engine_view.document,
                    );
                    engine_view.store.regenerate_rendering_in_viewport_threaded(
                        engine_view.tasks_tx.clone(),
                        false,
                        engine_view.camera.viewport(),
                        engine_view.camera.image_scale(),
                    );

                    EventPropagation::Stop
                }
                KeyboardKey::NavDown => {
                    let nudge_amount = if modifier_keys.contains(&ModifierKey::KeyboardCtrl) {
                        engine_view.camera.size()[1]
                    } else {
                        engine_view.camera.size()[1] * MOVE_VIEW_FACTOR
                    };
                    widget_flags |= engine_view.camera.nudge_by(
                        nudge_amount,
                        NudgeDirection::South,
                        engine_view.document,
                    );
                    engine_view.store.regenerate_rendering_in_viewport_threaded(
                        engine_view.tasks_tx.clone(),
                        false,
                        engine_view.camera.viewport(),
                        engine_view.camera.image_scale(),
                    );

                    EventPropagation::Stop
                }
                KeyboardKey::NavLeft => {
                    let nudge_amount = if modifier_keys.contains(&ModifierKey::KeyboardCtrl) {
                        engine_view.camera.size()[0]
                    } else {
                        engine_view.camera.size()[0] * MOVE_VIEW_FACTOR
                    };
                    widget_flags |= engine_view.camera.nudge_by(
                        nudge_amount,
                        NudgeDirection::West,
                        engine_view.document,
                    );
                    engine_view.store.regenerate_rendering_in_viewport_threaded(
                        engine_view.tasks_tx.clone(),
                        false,
                        engine_view.camera.viewport(),
                        engine_view.camera.image_scale(),
                    );

                    EventPropagation::Stop
                }
                KeyboardKey::NavRight => {
                    let nudge_amount = if modifier_keys.contains(&ModifierKey::KeyboardCtrl) {
                        engine_view.camera.size()[0]
                    } else {
                        engine_view.camera.size()[0] * MOVE_VIEW_FACTOR
                    };
                    widget_flags |= engine_view.camera.nudge_by(
                        nudge_amount,
                        NudgeDirection::East,
                        engine_view.document,
                    );
                    engine_view.store.regenerate_rendering_in_viewport_threaded(
                        engine_view.tasks_tx.clone(),
                        false,
                        engine_view.camera.viewport(),
                        engine_view.camera.image_scale(),
                    );

                    EventPropagation::Stop
                }
                _ => EventPropagation::Proceed,
            },
        };

        (propagate, widget_flags)
    }

    fn handle_pen_progress(
        &mut self,
        progress: PenProgress,
        engine_view: &mut EngineViewMut,
    ) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();

        // While the shortcut that armed a temporary style override is held, the override lasts
        // across finished strokes, and ends when the shortcut is released
        // (see `handle_released_shortcut_key()`).
        //
        // If the shortcut was already released while the pen was still in progress (e.g. the
        // selector with an active selection), the override is taken once the pen has finished.
        if progress == PenProgress::Finished
            && self.held_temporary_shortcut_key.is_none()
            && self.pen_mode_state.take_style_override().is_some()
        {
            widget_flags.refresh_ui = true;
            widget_flags |= self.reinstall_pen_current_style(engine_view);
        }

        self.progress = progress;

        widget_flags
    }

    fn handle_changed_pen_style(&mut self, engine_view: &mut EngineViewMut) -> WidgetFlags {
        let mut widget_flags = WidgetFlags::default();
        let current_style = self
            .pen_mode_state
            .current_style_w_override(&engine_view.config.pens_config);

        self.backlog_policy = match current_style {
            PenStyle::Brush => BacklogPolicy::Limit(Duration::from_millis(4)),
            PenStyle::Shaper => BacklogPolicy::Limit(Duration::from_millis(8)),
            PenStyle::Typewriter => BacklogPolicy::Limit(Duration::from_millis(33)),
            PenStyle::Eraser => BacklogPolicy::Limit(Duration::from_millis(33)),
            PenStyle::Selector => BacklogPolicy::Limit(Duration::from_millis(33)),
            PenStyle::Tools => BacklogPolicy::Disable,
        };

        // Report the current text input state.
        widget_flags.enable_text_input = Some(self.is_handling_text_input());
        widget_flags.redraw = true;

        widget_flags
    }
}

impl DrawableOnDoc for PenHolder {
    fn bounds_on_doc(&self, engine_view: &EngineView) -> Option<Aabb> {
        self.current_pen.bounds_on_doc(engine_view)
    }
    fn draw_on_doc(
        &self,
        cx: &mut piet_cairo::CairoRenderContext,
        engine_view: &EngineView,
    ) -> anyhow::Result<()> {
        cx.save().map_err(|e| anyhow::anyhow!("{e:?}"))?;

        self.current_pen.draw_on_doc(cx, engine_view)?;

        cx.restore().map_err(|e| anyhow::anyhow!("{e:?}"))?;
        Ok(())
    }
}

fn new_pen(pen_style: PenStyle) -> Pen {
    match pen_style {
        PenStyle::Brush => Pen::Brush(Brush::default()),
        PenStyle::Shaper => Pen::Shaper(Shaper::default()),
        PenStyle::Typewriter => Pen::Typewriter(Typewriter::default()),
        PenStyle::Eraser => Pen::Eraser(Eraser::default()),
        PenStyle::Selector => Pen::Selector(Selector::default()),
        PenStyle::Tools => Pen::Tools(Tools::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use p2d::math::Vector2;
    use rnote_compose::penpath::Element;
    use std::collections::HashSet;

    fn el(x: f64, y: f64) -> Element {
        Element::new(Vector2::new(x, y), 1.0)
    }

    fn erase_stroke(engine: &mut Engine, x: f64, now: Instant) {
        for i in 0..5 {
            let _ = engine.handle_pen_event(
                PenEvent::Down {
                    element: el(x + i as f64, 10.0),
                    modifier_keys: HashSet::new(),
                },
                None,
                now,
            );
        }
        let _ = engine.handle_pen_event(
            PenEvent::Up {
                element: el(x + 5.0, 10.0),
                modifier_keys: HashSet::new(),
            },
            None,
            now,
        );
    }

    /// The temporary style override of a held button must survive finished strokes.
    ///
    /// A stylus barrel button is pressed once, but multiple strokes can be drawn while it is held.
    #[test]
    fn temporary_override_survives_finished_stroke() {
        let mut engine = Engine::default();
        let now = Instant::now();

        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Brush(_)));

        // Barrel button pressed. Default shortcut: eraser, temporary.
        let _ = engine.handle_pressed_shortcut_key(ShortcutKey::StylusPrimaryButton, now);
        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Eraser(_)));

        // First stroke while the button is still held.
        erase_stroke(&mut engine, 10.0, now);
        assert!(
            matches!(engine.penholder.current_pen_ref(), Pen::Eraser(_)),
            "eraser override was dropped after the first finished stroke"
        );

        // Second stroke while the button is still held.
        erase_stroke(&mut engine, 30.0, now);
        assert!(
            matches!(engine.penholder.current_pen_ref(), Pen::Eraser(_)),
            "eraser override was dropped after the second finished stroke"
        );

        // Releasing the button ends the override and restores the previous pen.
        let _ = engine.handle_released_shortcut_key(Some(ShortcutKey::StylusPrimaryButton));
        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Brush(_)));
        assert_eq!(
            engine.config.read().pens_config.pen_mode_pen_style,
            PenStyle::Brush,
            "the base pen style must not be changed by a temporary override"
        );

        // Releasing an unrelated button must not end the override of the held one.
        let _ = engine.handle_pressed_shortcut_key(ShortcutKey::StylusPrimaryButton, now);
        let _ = engine.handle_released_shortcut_key(Some(ShortcutKey::StylusSecondaryButton));
        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Eraser(_)));
        let _ = engine.handle_released_shortcut_key(Some(ShortcutKey::StylusPrimaryButton));
        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Brush(_)));
    }

    fn pen_stroke(engine: &mut Engine, points: &[(f64, f64)], now: Instant) {
        let (last, rest) = points.split_last().unwrap();
        for &(x, y) in rest {
            let _ = engine.handle_pen_event(
                PenEvent::Down {
                    element: el(x, y),
                    modifier_keys: HashSet::new(),
                },
                None,
                now,
            );
        }
        let _ = engine.handle_pen_event(
            PenEvent::Up {
                element: el(last.0, last.1),
                modifier_keys: HashSet::new(),
            },
            None,
            now,
        );
    }

    /// Draws a brush stroke and returns the number of strokes in the store.
    fn draw_brush_stroke(engine: &mut Engine, now: Instant) -> usize {
        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Brush(_)));
        let points: Vec<(f64, f64)> = (0..20).map(|i| (100.0 + i as f64 * 5.0, 100.0)).collect();
        pen_stroke(engine, &points, now);
        engine.store.stroke_keys_as_rendered().len()
    }

    fn rectangle_select(engine: &mut Engine, from: (f64, f64), to: (f64, f64), now: Instant) {
        let points: Vec<(f64, f64)> = (0..=10)
            .map(|i| {
                let t = i as f64 / 10.0;
                (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
            })
            .collect();
        pen_stroke(engine, &points, now);
    }

    /// Holding the stylus button that is mapped to a temporary selector and boxing strokes must
    /// select them, and the selection must stay usable after the button is released
    /// (like upstream, where the selector override lasts until the selection is finished).
    #[test]
    fn temporary_selector_selection_survives_button_release() {
        let mut engine = Engine::default();
        let now = Instant::now();
        engine.config.write().pens_config.selector_config.style =
            crate::pens::pensconfig::selectorconfig::SelectorStyle::Rectangle;

        assert_eq!(draw_brush_stroke(&mut engine, now), 1);

        // Barrel button held. Default shortcut: selector, temporary.
        let _ = engine.handle_pressed_shortcut_key(ShortcutKey::StylusSecondaryButton, now);
        assert!(matches!(
            engine.penholder.current_pen_ref(),
            Pen::Selector(_)
        ));

        // Box the stroke while holding the button.
        rectangle_select(&mut engine, (50.0, 50.0), (250.0, 150.0), now);
        assert!(matches!(
            engine.penholder.current_pen_ref(),
            Pen::Selector(_)
        ));
        assert_eq!(
            engine.store.selection_keys_as_rendered().len(),
            1,
            "boxing a stroke with the held selector button must select it"
        );

        // Releasing the button must keep the selection and the selector, so it can be moved.
        let _ = engine.handle_released_shortcut_key(Some(ShortcutKey::StylusSecondaryButton));
        assert!(
            matches!(engine.penholder.current_pen_ref(), Pen::Selector(_)),
            "releasing the button must not drop the selector while a selection is active"
        );
        assert_eq!(
            engine.store.selection_keys_as_rendered().len(),
            1,
            "releasing the button must not deselect the selection"
        );

        // Drag the selection (without the button) - it must move. The first down event starts
        // the translation, the following down events move it by 10 each.
        let bounds_before = engine
            .store
            .bounds_for_strokes(&engine.store.selection_keys_as_rendered())
            .unwrap();
        pen_stroke(
            &mut engine,
            &[
                (150.0, 100.0),
                (160.0, 110.0),
                (170.0, 120.0),
                (180.0, 130.0),
            ],
            now,
        );
        assert!(matches!(
            engine.penholder.current_pen_ref(),
            Pen::Selector(_)
        ));
        let bounds_after = engine
            .store
            .bounds_for_strokes(&engine.store.selection_keys_as_rendered())
            .unwrap();
        assert!(
            (bounds_after.mins.x - bounds_before.mins.x - 20.0).abs() < 1.0,
            "the selection must be movable after the button release: {bounds_before:?} -> {bounds_after:?}"
        );

        // Tapping outside of the selection finishes it and returns to the previous pen.
        pen_stroke(&mut engine, &[(600.0, 500.0), (600.0, 500.0)], now);
        assert!(engine.store.selection_keys_as_rendered().is_empty());
        assert!(
            matches!(engine.penholder.current_pen_ref(), Pen::Brush(_)),
            "the selector override must end when the selection is finished"
        );
        assert_eq!(
            engine.config.read().pens_config.pen_mode_pen_style,
            PenStyle::Brush
        );
    }

    /// After a selection made with the held button, pressing the button again and boxing other
    /// strokes must make a new selection (see #888).
    #[test]
    fn temporary_selector_new_selection_with_button_again() {
        let mut engine = Engine::default();
        let now = Instant::now();
        engine.config.write().pens_config.selector_config.style =
            crate::pens::pensconfig::selectorconfig::SelectorStyle::Rectangle;

        assert_eq!(draw_brush_stroke(&mut engine, now), 1);
        let points: Vec<(f64, f64)> = (0..20).map(|i| (100.0 + i as f64 * 5.0, 300.0)).collect();
        pen_stroke(&mut engine, &points, now);
        let keys = engine.store.stroke_keys_as_rendered();
        assert_eq!(keys.len(), 2);

        let _ = engine.handle_pressed_shortcut_key(ShortcutKey::StylusSecondaryButton, now);
        rectangle_select(&mut engine, (50.0, 50.0), (250.0, 150.0), now);
        let _ = engine.handle_released_shortcut_key(Some(ShortcutKey::StylusSecondaryButton));
        let first_selection = engine.store.selection_keys_as_rendered();
        assert_eq!(first_selection.len(), 1);

        let _ = engine.handle_pressed_shortcut_key(ShortcutKey::StylusSecondaryButton, now);
        rectangle_select(&mut engine, (50.0, 250.0), (250.0, 350.0), now);
        let second_selection = engine.store.selection_keys_as_rendered();
        assert_eq!(second_selection.len(), 1);
        assert_ne!(first_selection, second_selection);
        let _ = engine.handle_released_shortcut_key(Some(ShortcutKey::StylusSecondaryButton));
        assert!(matches!(
            engine.penholder.current_pen_ref(),
            Pen::Selector(_)
        ));
    }

    /// An empty selector box while the button is held keeps the selector until the release.
    #[test]
    fn temporary_selector_empty_box_ends_on_release() {
        let mut engine = Engine::default();
        let now = Instant::now();
        engine.config.write().pens_config.selector_config.style =
            crate::pens::pensconfig::selectorconfig::SelectorStyle::Rectangle;

        let _ = engine.handle_pressed_shortcut_key(ShortcutKey::StylusSecondaryButton, now);
        rectangle_select(&mut engine, (400.0, 400.0), (450.0, 450.0), now);
        // Still held: the selector stays for another try.
        assert!(matches!(
            engine.penholder.current_pen_ref(),
            Pen::Selector(_)
        ));
        let _ = engine.handle_released_shortcut_key(Some(ShortcutKey::StylusSecondaryButton));
        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Brush(_)));
    }

    /// Releasing the eraser button in the middle of a stroke ends the override once the stroke is
    /// finished.
    #[test]
    fn temporary_override_released_mid_stroke_ends_on_finish() {
        let mut engine = Engine::default();
        let now = Instant::now();

        let _ = engine.handle_pressed_shortcut_key(ShortcutKey::StylusPrimaryButton, now);
        let _ = engine.handle_pen_event(
            PenEvent::Down {
                element: el(10.0, 10.0),
                modifier_keys: HashSet::new(),
            },
            None,
            now,
        );
        let _ = engine.handle_released_shortcut_key(Some(ShortcutKey::StylusPrimaryButton));
        let _ = engine.handle_pen_event(
            PenEvent::Up {
                element: el(20.0, 10.0),
                modifier_keys: HashSet::new(),
            },
            None,
            now,
        );
        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Brush(_)));
    }

    /// A keyboard shortcut set to temporary mode must also end on key release.
    #[test]
    fn temporary_override_ends_on_shortcut_key_release() {
        let mut engine = Engine::default();
        let now = Instant::now();

        engine.config.write().pens_config.shortcuts.insert(
            ShortcutKey::KeyboardCtrlSpace,
            ShortcutAction::ChangePenStyle {
                style: PenStyle::Tools,
                mode: ShortcutMode::Temporary,
            },
        );

        let _ = engine.handle_pressed_shortcut_key(ShortcutKey::KeyboardCtrlSpace, now);
        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Tools(_)));

        // The space key is released, the ctrl modifier keys are released afterwards.
        let _ = engine.handle_released_shortcut_key(Some(ShortcutKey::KeyboardCtrlSpace));
        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Brush(_)));

        // A modifier release without a registered shortcut only ends an override that was
        // armed by a keyboard shortcut.
        let _ = engine.handle_pressed_shortcut_key(ShortcutKey::StylusPrimaryButton, now);
        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Eraser(_)));
        let _ = engine.handle_released_shortcut_key(None);
        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Eraser(_)));
        let _ = engine.handle_released_shortcut_key(Some(ShortcutKey::StylusPrimaryButton));
        assert!(matches!(engine.penholder.current_pen_ref(), Pen::Brush(_)));
    }
}
