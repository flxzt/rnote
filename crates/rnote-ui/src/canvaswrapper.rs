// Imports
use crate::{RnAppWindow, RnCanvas, RnContextMenu, canvas::reject_pointer_input};
use gtk4::{
    CompositeTemplate, CornerType, EventControllerMotion, EventControllerScroll,
    EventControllerScrollFlags, EventSequenceState, Gesture, GestureClick, GestureDrag,
    GestureLongPress, GestureRotate, GestureZoom, PropagationPhase, ScrolledWindow, Widget, gdk,
    glib, glib::clone, graphene, prelude::*, subclass::prelude::*,
};
use once_cell::sync::Lazy;
use p2d::math::Vector2;
use rnote_compose::penevent::ShortcutKey;
use rnote_engine::Camera;
use rnote_engine::ext::GraphenePointExt;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

#[derive(Debug, Default)]
struct Connections {
    appwindow_disable_zoom_gesture_bind: Option<glib::Binding>,
    appwindow_disable_rotation_gesture_bind: Option<glib::Binding>,
    appwindow_show_scrollbars_bind: Option<glib::Binding>,
    appwindow_inertial_scrolling_bind: Option<glib::Binding>,
    appwindow_righthanded_bind: Option<glib::Binding>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ViewGestureMode {
    #[default]
    Undecided,
    Zoom,
    ZoomRotation,
}

/// The scale change required before committing to zooming.
const GESTURE_ZOOM_ACTIVATION: f64 = 0.06;
/// The rotation required before committing to zooming and rotating.
const GESTURE_ROTATION_ACTIVATION: f64 = 6_f64.to_radians();

#[derive(Clone, Copy, Debug)]
struct ViewGestureState {
    scale: f64,
    rotation: f64,
    start_zoom: f64,
    start_rotation: f64,
    anchor: Vector2,
    mode: ViewGestureMode,
}

impl ViewGestureState {
    fn pick_mode(&mut self) {
        if self.mode != ViewGestureMode::Undecided {
            return;
        }

        let zoom_score = (self.scale - 1.0).abs() / GESTURE_ZOOM_ACTIVATION;

        // Use the shortest angular distance for the decision.
        let rotation = self.rotation.min(std::f64::consts::TAU - self.rotation);
        let rotation_score = rotation / GESTURE_ROTATION_ACTIVATION;

        if rotation_score >= 1.0 && rotation_score > zoom_score {
            self.mode = ViewGestureMode::ZoomRotation;
        } else if zoom_score >= 1.0 {
            self.mode = ViewGestureMode::Zoom;
        }
    }
}

#[derive(Debug, Default)]
struct ViewGestureTracker {
    state: Cell<Option<ViewGestureState>>,
}

impl ViewGestureTracker {
    fn gesture_center(gesture: &impl IsA<Gesture>, camera: &Camera) -> Vector2 {
        gesture
            .bounding_box_center()
            .map(|(x, y)| Vector2::new(x, y))
            .unwrap_or_else(|| camera.size() * 0.5)
    }

    fn begin(&self, canvas: &RnCanvas, gesture: &impl IsA<Gesture>) {
        if self.state.get().is_some() {
            return;
        }

        let center = Self::gesture_center(gesture, &canvas.engine_ref().camera);

        self.state.set(Some(ViewGestureState {
            scale: 1.0,
            rotation: 0.0,
            start_zoom: canvas.engine_ref().camera.total_zoom(),
            start_rotation: canvas.engine_ref().camera.rotation(),
            anchor: canvas
                .engine_ref()
                .camera
                .transform()
                .inverse()
                .transform_point2(center),
            mode: ViewGestureMode::Undecided,
        }));
    }

    fn end(&self) {
        self.state.set(None);
    }

    fn update(
        &self,
        canvas: &RnCanvas,
        gesture: &impl IsA<Gesture>,
        mutate: impl FnOnce(&mut ViewGestureState),
    ) {
        let Some(mut state) = self.state.get() else {
            return;
        };

        mutate(&mut state);
        state.pick_mode();
        self.state.set(Some(state));

        let center = Self::gesture_center(gesture, &canvas.engine_ref().camera);

        // Always apply zoom.
        let new_zoom = (state.start_zoom * state.scale).clamp(Camera::ZOOM_MIN, Camera::ZOOM_MAX);
        let mut widget_flags = canvas.engine_mut().zoom_w_timeout(new_zoom);

        // Only apply rotation if it wins the decision.
        if state.mode == ViewGestureMode::ZoomRotation {
            let new_rotation = state.start_rotation + state.rotation;
            widget_flags |= canvas.engine_mut().camera_set_rotation(new_rotation);
        }

        // Keep the initial center point under the current center.
        let new_offset = canvas
            .engine_ref()
            .camera
            .document_to_view_transform()
            .transform_point2(state.anchor)
            - center;
        widget_flags |= canvas.engine_mut().camera_set_offset_expand(new_offset);

        canvas.emit_handle_widget_flags(widget_flags);
    }
}

mod imp {
    use super::*;

    #[derive(Debug, CompositeTemplate)]
    #[template(resource = "/com/github/flxzt/rnote/ui/canvaswrapper.ui")]
    pub(crate) struct RnCanvasWrapper {
        pub(super) connections: RefCell<Connections>,
        pub(crate) canvas_touch_drawing_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(crate) show_scrollbars: Cell<bool>,
        pub(crate) disable_zoom_gesture: Cell<bool>,
        pub(crate) disable_rotation_gesture: Cell<bool>,
        pub(crate) inertial_scrolling: Cell<bool>,
        pub(crate) pointer_pos: Cell<Option<Vector2>>,
        pub(crate) last_contextmenu_pos: Cell<Option<Vector2>>,
        gesture_tracker: ViewGestureTracker,

        pub(crate) pointer_motion_controller: EventControllerMotion,
        pub(crate) canvas_drag_gesture: GestureDrag,
        pub(crate) canvas_zoom_gesture: GestureZoom,
        pub(crate) canvas_rotate_gesture: GestureRotate,
        pub(crate) canvas_multi_press_gesture: GestureClick,
        pub(crate) canvas_zoom_scroll_controller: EventControllerScroll,
        pub(crate) canvas_mouse_drag_middle_gesture: GestureDrag,
        pub(crate) canvas_alt_drag_gesture: GestureDrag,
        pub(crate) canvas_alt_shift_drag_gesture: GestureDrag,
        pub(crate) touch_two_finger_long_press_gesture: GestureLongPress,
        pub(crate) touch_long_press_gesture: GestureLongPress,

        #[template_child]
        pub(crate) scroller: TemplateChild<ScrolledWindow>,
        #[template_child]
        pub(crate) canvas: TemplateChild<RnCanvas>,
        #[template_child]
        pub(crate) contextmenu: TemplateChild<RnContextMenu>,
    }

    impl Default for RnCanvasWrapper {
        fn default() -> Self {
            let pointer_motion_controller = EventControllerMotion::builder()
                .name("pointer_motion_controller")
                .propagation_phase(PropagationPhase::Capture)
                .build();

            // This allows touch dragging and dragging with pointer in the empty space around the canvas.
            // All relevant pointer events for drawing are captured and denied for propagation before they arrive at this gesture.
            let canvas_drag_gesture = GestureDrag::builder()
                .name("canvas_drag_gesture")
                .button(gdk::BUTTON_PRIMARY)
                .exclusive(true)
                .propagation_phase(PropagationPhase::Bubble)
                .build();

            let canvas_zoom_gesture = GestureZoom::builder()
                .name("canvas_zoom_gesture")
                .propagation_phase(PropagationPhase::Capture)
                .build();

            let canvas_rotate_gesture = GestureRotate::builder()
                .name("canvas_rotate_gesture")
                .propagation_phase(PropagationPhase::Capture)
                .build();

            let canvas_multi_press_gesture = GestureClick::builder()
                .name("canvas_multi_press_gesture")
                .button(gdk::BUTTON_PRIMARY)
                .exclusive(true)
                .propagation_phase(PropagationPhase::Capture)
                .build();

            let canvas_zoom_scroll_controller = EventControllerScroll::builder()
                .name("canvas_zoom_scroll_controller")
                .propagation_phase(PropagationPhase::Bubble)
                .flags(EventControllerScrollFlags::VERTICAL)
                .build();

            let canvas_mouse_drag_middle_gesture = GestureDrag::builder()
                .name("canvas_mouse_drag_middle_gesture")
                .button(gdk::BUTTON_MIDDLE)
                .exclusive(true)
                .propagation_phase(PropagationPhase::Bubble)
                .build();

            // alt + drag for panning with pointer
            let canvas_alt_drag_gesture = GestureDrag::builder()
                .name("canvas_alt_drag_gesture")
                .button(gdk::BUTTON_PRIMARY)
                .exclusive(true)
                .propagation_phase(PropagationPhase::Capture)
                .build();

            // alt + shift + drag for zooming with pointer
            let canvas_alt_shift_drag_gesture = GestureDrag::builder()
                .name("canvas_alt_shift_drag_gesture")
                .button(gdk::BUTTON_PRIMARY)
                .exclusive(true)
                .propagation_phase(PropagationPhase::Capture)
                .build();

            let touch_two_finger_long_press_gesture = GestureLongPress::builder()
                .name("touch_two_finger_long_press_gesture")
                .touch_only(true)
                .n_points(2)
                // activate a bit quicker
                .delay_factor(0.8)
                .propagation_phase(PropagationPhase::Capture)
                .build();

            let touch_long_press_gesture = GestureLongPress::builder()
                .name("touch_long_press_gesture")
                .touch_only(true)
                .build();

            Self {
                connections: RefCell::new(Connections::default()),
                canvas_touch_drawing_handler: RefCell::new(None),
                show_scrollbars: Cell::new(false),
                disable_zoom_gesture: Cell::new(false),
                disable_rotation_gesture: Cell::new(false),
                inertial_scrolling: Cell::new(true),
                pointer_pos: Cell::new(None),
                last_contextmenu_pos: Cell::new(None),
                gesture_tracker: ViewGestureTracker::default(),

                pointer_motion_controller,
                canvas_drag_gesture,
                canvas_zoom_gesture,
                canvas_rotate_gesture,
                canvas_multi_press_gesture,
                canvas_zoom_scroll_controller,
                canvas_mouse_drag_middle_gesture,
                canvas_alt_drag_gesture,
                canvas_alt_shift_drag_gesture,
                touch_two_finger_long_press_gesture,
                touch_long_press_gesture,

                scroller: TemplateChild::<ScrolledWindow>::default(),
                canvas: TemplateChild::<RnCanvas>::default(),
                contextmenu: TemplateChild::<RnContextMenu>::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnCanvasWrapper {
        const NAME: &'static str = "RnCanvasWrapper";
        type Type = super::RnCanvasWrapper;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnCanvasWrapper {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            // Add input controllers
            self.scroller
                .add_controller(self.pointer_motion_controller.clone());
            self.scroller
                .add_controller(self.canvas_drag_gesture.clone());
            self.scroller
                .add_controller(self.canvas_zoom_gesture.clone());
            self.scroller
                .add_controller(self.canvas_rotate_gesture.clone());
            self.scroller
                .add_controller(self.canvas_multi_press_gesture.clone());
            self.scroller
                .add_controller(self.canvas_zoom_scroll_controller.clone());
            self.scroller
                .add_controller(self.canvas_mouse_drag_middle_gesture.clone());
            self.scroller
                .add_controller(self.canvas_alt_drag_gesture.clone());
            self.scroller
                .add_controller(self.canvas_alt_shift_drag_gesture.clone());
            self.scroller
                .add_controller(self.touch_two_finger_long_press_gesture.clone());
            self.canvas
                .add_controller(self.touch_long_press_gesture.clone());

            // group
            self.touch_two_finger_long_press_gesture
                .group_with(&self.canvas_zoom_gesture);
            self.canvas_rotate_gesture
                .group_with(&self.canvas_zoom_gesture);

            self.setup_input();

            let canvas_touch_drawing_handler = self.canvas.connect_notify_local(
                Some("touch-drawing"),
                clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |_canvas, _pspec| {
                        // Disable touch gestures and kinetic scrolling when touch drawing is enabled.
                        canvaswrapper.imp().canvas_kinetic_scrolling_update();
                        canvaswrapper.imp().canvas_touch_gestures_update();
                    }
                ),
            );

            self.canvas_touch_drawing_handler
                .replace(Some(canvas_touch_drawing_handler));
        }

        fn dispose(&self) {
            self.obj().disconnect_connections();

            if let Some(handler) = self.canvas_touch_drawing_handler.take() {
                self.canvas.disconnect(handler);
            }

            // the engine task handler needs to be be aborted here,
            // else a reference of the canvas is held forever in the handler causing a memory leak.
            self.canvas.abort_engine_task_handler();

            self.dispose_template();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: Lazy<Vec<glib::ParamSpec>> = Lazy::new(|| {
                vec![
                    glib::ParamSpecBoolean::builder("show-scrollbars")
                        .default_value(false)
                        .build(),
                    glib::ParamSpecBoolean::builder("disable-zoom-gesture")
                        .default_value(false)
                        .build(),
                    glib::ParamSpecBoolean::builder("disable-rotation-gesture")
                        .default_value(false)
                        .build(),
                    glib::ParamSpecBoolean::builder("inertial-scrolling")
                        .default_value(true)
                        .build(),
                ]
            });
            PROPERTIES.as_ref()
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "show-scrollbars" => self.show_scrollbars.get().to_value(),
                "disable-zoom-gesture" => self.disable_zoom_gesture.get().to_value(),
                "disable-rotation-gesture" => self.disable_rotation_gesture.get().to_value(),
                "inertial-scrolling" => self.inertial_scrolling.get().to_value(),
                _ => unimplemented!(),
            }
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "show-scrollbars" => {
                    let show_scrollbars = value
                        .get::<bool>()
                        .expect("The value needs to be of type `bool`");
                    self.show_scrollbars.replace(show_scrollbars);

                    self.scroller.hscrollbar().set_visible(show_scrollbars);
                    self.scroller.vscrollbar().set_visible(show_scrollbars);
                }
                "disable-zoom-gesture" => {
                    let disable_zoom_gesture = value
                        .get::<bool>()
                        .expect("The value needs to be of type `bool`");
                    self.disable_zoom_gesture.replace(disable_zoom_gesture);
                    self.canvas_touch_gestures_update();
                }
                "disable-rotation-gesture" => {
                    let disable_rotation_gesture = value
                        .get::<bool>()
                        .expect("The value needs to be of type `bool`");
                    self.disable_rotation_gesture
                        .replace(disable_rotation_gesture);
                    self.canvas_touch_gestures_update();
                }
                "inertial-scrolling" => {
                    let inertial_scrolling = value
                        .get::<bool>()
                        .expect("The value needs to be of type `bool`");

                    self.inertial_scrolling.replace(inertial_scrolling);
                    self.canvas_kinetic_scrolling_update();
                }
                _ => unimplemented!(),
            }
        }
    }

    impl WidgetImpl for RnCanvasWrapper {}

    impl RnCanvasWrapper {
        fn canvas_touch_gestures_update(&self) {
            let touch_drawing = self.canvas.touch_drawing();
            let propagation_phase = |blocked: bool| {
                if blocked || touch_drawing {
                    PropagationPhase::None
                } else {
                    PropagationPhase::Capture
                }
            };

            self.canvas_zoom_gesture
                .set_propagation_phase(propagation_phase(self.disable_zoom_gesture.get()));
            self.canvas_rotate_gesture
                .set_propagation_phase(propagation_phase(self.disable_rotation_gesture.get()));
        }

        fn canvas_kinetic_scrolling_update(&self) {
            self.scroller.set_kinetic_scrolling(
                !self.canvas.touch_drawing() && self.inertial_scrolling.get(),
            );
        }

        fn workaround_disable_kinetic_scrolling(&self) {
            let scroller = self.scroller.get();
            self.canvas
                .workaround_disable_kinetic_scrolling(Some(&scroller));
        }

        fn workaround_restore_kinetic_scrolling(&self) {
            let scroller = self.scroller.get();
            self.canvas
                .workaround_restore_kinetic_scrolling(Some(&scroller));
        }

        pub(super) fn workaround_cancel_kinetic_scrolling_for_zoom(&self) {
            self.workaround_disable_kinetic_scrolling();
            self.workaround_restore_kinetic_scrolling();
        }

        fn setup_input(&self) {
            let obj = self.obj();

            {
                self.pointer_motion_controller.connect_motion(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |_, x, y| {
                        canvaswrapper
                            .imp()
                            .pointer_pos
                            .set(Some(Vector2::new(x, y)));
                    }
                ));

                self.pointer_motion_controller.connect_leave(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |_| {
                        canvaswrapper.imp().pointer_pos.set(None);
                    }
                ));
            }

            // zoom scrolling with <ctrl> + scroll
            // zoom rotation with <alt> + scroll
            {
                self.canvas_zoom_scroll_controller.connect_scroll(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    #[upgrade_or]
                    glib::Propagation::Proceed,
                    move |controller, _, dy| {
                        let modifiers = controller.current_event_state();

                        if modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
                            // workaround for https://gitlab.gnome.org/GNOME/gtk/-/issues/187
                            canvaswrapper
                                .imp()
                                .workaround_cancel_kinetic_scrolling_for_zoom();

                            let canvas = canvaswrapper.canvas();
                            let old_zoom = canvas.engine_ref().camera.total_zoom();
                            let new_zoom = if dy < 0.0 {
                                old_zoom * (1.0 - dy * RnCanvas::ZOOM_SCROLL_STEP)
                            } else {
                                old_zoom * (1.0 / (1.0 + dy * RnCanvas::ZOOM_SCROLL_STEP))
                            };

                            if (Camera::ZOOM_MIN..=Camera::ZOOM_MAX).contains(&new_zoom) {
                                let camera_offset = canvas.engine_ref().camera.offset();
                                let camera_size = canvas.engine_ref().camera.size();
                                let screen_offset = canvaswrapper
                                    .imp()
                                    .pointer_pos
                                    .get()
                                    .map(|p| {
                                        let p = canvaswrapper
                                            .compute_point(
                                                &canvas,
                                                &graphene::Point::from_p2d_vec(p),
                                            )
                                            .unwrap();
                                        p.to_p2d_vec()
                                    })
                                    .unwrap_or_else(|| camera_size * 0.5);
                                let new_camera_offset =
                                    (((camera_offset + screen_offset) / old_zoom) * new_zoom)
                                        - screen_offset;

                                let mut widget_flags = canvas.engine_mut().zoom_w_timeout(new_zoom);
                                widget_flags |= canvas
                                    .engine_mut()
                                    .camera_set_offset_expand(new_camera_offset);
                                canvas.emit_handle_widget_flags(widget_flags);
                            }

                            glib::Propagation::Stop
                        } else if modifiers.contains(gdk::ModifierType::ALT_MASK) {
                            let canvas = canvaswrapper.canvas();

                            let old_rotation = canvas.engine_ref().camera.rotation();
                            let camera_size = canvas.engine_ref().camera.size();

                            let new_rotation = old_rotation - dy * RnCanvas::ROTATION_SCROLL_STEP;

                            // pivot point in surface coordinates (pointer with fallback to center).
                            let screen_pivot = canvaswrapper
                                .imp()
                                .pointer_pos
                                .get()
                                .map(|p| {
                                    let p = canvaswrapper
                                        .compute_point(&canvas, &graphene::Point::from_p2d_vec(p))
                                        .unwrap();
                                    p.to_p2d_vec()
                                })
                                .unwrap_or_else(|| camera_size * 0.5);

                            // calculate pivot point in document coordinates
                            let transform_inv = canvas.engine_ref().camera.transform().inverse();
                            let document_pivot = transform_inv.transform_point2(screen_pivot);

                            // apply rotation
                            let mut widget_flags =
                                canvas.engine_mut().camera_set_rotation(new_rotation);

                            // transform pivot point back into view coordinates with new rotation
                            // (without offset) and calculate the offset needed for fixating the
                            // pivot point
                            let transform = canvas.engine_ref().camera.document_to_view_transform();
                            let new_camera_offset =
                                transform.transform_point2(document_pivot) - screen_pivot;

                            // apply offset
                            widget_flags |= canvas
                                .engine_mut()
                                .camera_set_offset_expand(new_camera_offset);

                            canvas.emit_handle_widget_flags(widget_flags);

                            glib::Propagation::Stop
                        } else {
                            glib::Propagation::Proceed
                        }
                    }
                ));
            }

            // Drag canvas gesture
            {
                let touch_drag_start = Rc::new(Cell::new(Vector2::ZERO));

                self.canvas_drag_gesture.connect_drag_begin(clone!(
                    #[strong]
                    touch_drag_start,
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |gesture, _, _| {
                        // We don't claim the sequence, because we we want to allow touch zooming.
                        // When the zoom gesture is recognized, it claims it and denies this touch drag gesture.

                        if let Some(event) = gesture.current_event()
                            && event.device_tool().is_some()
                        {
                            let pressure = event.axis(gdk::AxisUse::Pressure);
                            if pressure.is_some_and(|p| p <= 0.0) {
                                gesture.set_state(EventSequenceState::Denied);
                                return;
                            }
                        }

                        touch_drag_start.set(canvaswrapper.canvas().engine_ref().camera.offset());
                    }
                ));
                self.canvas_drag_gesture.connect_drag_update(clone!(
                    #[strong]
                    touch_drag_start,
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |_, x, y| {
                        let canvas = canvaswrapper.canvas();
                        let new_offset = touch_drag_start.get() - Vector2::new(x, y);
                        let widget_flags = canvas.engine_mut().camera_set_offset_expand(new_offset);
                        canvas.emit_handle_widget_flags(widget_flags);
                    }
                ));
                self.canvas_drag_gesture.connect_drag_end(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |_, _, _| {
                        let widget_flags = canvaswrapper
                            .canvas()
                            .engine_mut()
                            .update_rendering_current_viewport();
                        canvaswrapper
                            .canvas()
                            .emit_handle_widget_flags(widget_flags);
                    }
                ));
            }

            // Move Canvas with middle mouse button
            {
                let mouse_drag_start = Rc::new(Cell::new(Vector2::ZERO));

                self.canvas_mouse_drag_middle_gesture
                    .connect_drag_begin(clone!(
                        #[strong]
                        mouse_drag_start,
                        #[weak(rename_to=canvaswrapper)]
                        obj,
                        move |gesture, _, _| {
                            // Stylus hover can trigger button events; ignore pan without pressure.
                            if let Some(event) = gesture.current_event()
                                && event.device_tool().is_some()
                            {
                                let pressure = event.axis(gdk::AxisUse::Pressure);
                                if pressure.is_some_and(|p| p <= 0.0) {
                                    gesture.set_state(EventSequenceState::Denied);
                                    return;
                                }
                            }

                            mouse_drag_start
                                .set(canvaswrapper.canvas().engine_ref().camera.offset());
                        }
                    ));
                self.canvas_mouse_drag_middle_gesture
                    .connect_drag_update(clone!(
                        #[strong]
                        mouse_drag_start,
                        #[weak(rename_to=canvaswrapper)]
                        obj,
                        move |_, x, y| {
                            let canvas = canvaswrapper.canvas();
                            let new_offset = mouse_drag_start.get() - Vector2::new(x, y);
                            let widget_flags =
                                canvas.engine_mut().camera_set_offset_expand(new_offset);
                            canvas.emit_handle_widget_flags(widget_flags);
                        }
                    ));
                self.canvas_mouse_drag_middle_gesture
                    .connect_drag_end(clone!(
                        #[weak(rename_to=canvaswrapper)]
                        obj,
                        move |_, _, _| {
                            let widget_flags = canvaswrapper
                                .canvas()
                                .engine_mut()
                                .update_rendering_current_viewport();
                            canvaswrapper
                                .canvas()
                                .emit_handle_widget_flags(widget_flags);
                        }
                    ));
            }

            // Canvas gesture zooming with dragging
            {
                self.canvas_zoom_gesture.connect_begin(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |gesture, _| {
                        gesture.set_state(EventSequenceState::Claimed);

                        // workaround for https://gitlab.gnome.org/GNOME/gtk/-/issues/187
                        canvaswrapper.imp().workaround_disable_kinetic_scrolling();

                        let canvas = canvaswrapper.canvas();
                        canvaswrapper.imp().gesture_tracker.begin(&canvas, gesture);
                    }
                ));

                self.canvas_zoom_gesture.connect_scale_changed(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |gesture, scale| {
                        let canvas = canvaswrapper.canvas();
                        canvaswrapper
                            .imp()
                            .gesture_tracker
                            .update(&canvas, gesture, |state| {
                                state.scale = scale;
                            });
                    }
                ));

                self.canvas_zoom_gesture.connect_end(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |_gesture, _event_sequence| {
                        // workaround for https://gitlab.gnome.org/GNOME/gtk/-/issues/187
                        canvaswrapper.imp().workaround_restore_kinetic_scrolling();

                        canvaswrapper.imp().gesture_tracker.end();

                        let widget_flags = canvaswrapper
                            .canvas()
                            .engine_mut()
                            .update_rendering_current_viewport();
                        canvaswrapper
                            .canvas()
                            .emit_handle_widget_flags(widget_flags);
                    }
                ));

                self.canvas_zoom_gesture.connect_cancel(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |_gesture, _event_sequence| {
                        // workaround for https://gitlab.gnome.org/GNOME/gtk/-/issues/187
                        canvaswrapper.imp().workaround_restore_kinetic_scrolling();

                        canvaswrapper.imp().gesture_tracker.end();

                        let widget_flags = canvaswrapper
                            .canvas()
                            .engine_mut()
                            .update_rendering_current_viewport();
                        canvaswrapper
                            .canvas()
                            .emit_handle_widget_flags(widget_flags);
                    }
                ));
            }

            // Canvas gesture rotating
            {
                self.canvas_rotate_gesture.connect_begin(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |gesture, _| {
                        gesture.set_state(EventSequenceState::Claimed);

                        let canvas = canvaswrapper.canvas();
                        canvaswrapper.imp().gesture_tracker.begin(&canvas, gesture);
                    }
                ));

                self.canvas_rotate_gesture.connect_angle_changed(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |gesture, _angle, angle_delta| {
                        let canvas = canvaswrapper.canvas();
                        canvaswrapper
                            .imp()
                            .gesture_tracker
                            .update(&canvas, gesture, |state| {
                                state.rotation = angle_delta;
                            });
                    }
                ));

                self.canvas_rotate_gesture.connect_end(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |_gesture, _event_sequence| {
                        canvaswrapper.imp().gesture_tracker.end();

                        let widget_flags = canvaswrapper
                            .canvas()
                            .engine_mut()
                            .update_rendering_current_viewport();
                        canvaswrapper
                            .canvas()
                            .emit_handle_widget_flags(widget_flags);
                    }
                ));

                self.canvas_rotate_gesture.connect_cancel(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |gesture, _event_sequence| {
                        gesture.set_state(EventSequenceState::Denied);

                        canvaswrapper.imp().gesture_tracker.end();

                        let widget_flags = canvaswrapper
                            .canvas()
                            .engine_mut()
                            .update_rendering_current_viewport();
                        canvaswrapper
                            .canvas()
                            .emit_handle_widget_flags(widget_flags);
                    }
                ));
            }

            // Pan with alt + drag
            {
                let offset_start = Rc::new(Cell::new(Vector2::ZERO));

                self.canvas_alt_drag_gesture.connect_drag_begin(clone!(
                    #[strong]
                    offset_start,
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |gesture, _, _| {
                        let modifiers = gesture.current_event_state();

                        // At the start BUTTON1_MASK is not included
                        if modifiers.contains(gdk::ModifierType::ALT_MASK)
                            && !modifiers.contains(gdk::ModifierType::SHIFT_MASK)
                        {
                            gesture.set_state(EventSequenceState::Claimed);
                            offset_start.set(canvaswrapper.canvas().engine_ref().camera.offset());
                        } else {
                            gesture.set_state(EventSequenceState::Denied);
                        }
                    }
                ));

                self.canvas_alt_drag_gesture.connect_drag_update(clone!(
                    #[strong]
                    offset_start,
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |_, offset_x, offset_y| {
                        let canvas = canvaswrapper.canvas();
                        let new_offset = offset_start.get() - Vector2::new(offset_x, offset_y);
                        let widget_flags = canvas.engine_mut().camera_set_offset_expand(new_offset);
                        canvas.emit_handle_widget_flags(widget_flags);
                    }
                ));

                self.canvas_alt_drag_gesture.connect_drag_end(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |_, _, _| {
                        let widget_flags = canvaswrapper
                            .canvas()
                            .engine_mut()
                            .update_rendering_current_viewport();
                        canvaswrapper
                            .canvas()
                            .emit_handle_widget_flags(widget_flags);
                    }
                ));
            }

            // Double press to select word, triple press to select line
            {
                self.canvas_multi_press_gesture.connect_pressed(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |signal, n_press, _, _| {
                        // cycle through 0, 1, 2 - single, double, triple press
                        let action = (n_press - 1) % 3;

                        if action <= 0 {
                            // Single press or invalid press count
                            return;
                        }

                        let canvas = canvaswrapper.canvas();

                        if signal.current_event().is_none_or(|event| {
                            reject_pointer_input(&event, canvas.touch_drawing())
                        }) {
                            // Reject certain kinds of input (same behavior as canvas)
                            return;
                        }

                        match action {
                            // Double press
                            1 => canvas.engine_mut().text_select_closest_word(),
                            // Triple press
                            2 => canvas.engine_mut().text_select_closest_line(),
                            _ => unreachable!(),
                        }
                    }
                ));
            }

            // Zoom with alt + shift + drag
            {
                let zoom_begin = Rc::new(Cell::new(1_f64));
                let prev_offset = Rc::new(Cell::new(Vector2::ZERO));

                self.canvas_alt_shift_drag_gesture
                    .connect_drag_begin(clone!(
                        #[strong]
                        zoom_begin,
                        #[strong]
                        prev_offset,
                        #[weak(rename_to=canvaswrapper)]
                        obj,
                        move |gesture, _, _| {
                            let modifiers = gesture.current_event_state();

                            // At the start BUTTON1_MASK is not included
                            if modifiers.contains(gdk::ModifierType::ALT_MASK)
                                && modifiers.contains(gdk::ModifierType::SHIFT_MASK)
                            {
                                gesture.set_state(EventSequenceState::Claimed);

                                // workaround for https://gitlab.gnome.org/GNOME/gtk/-/issues/187
                                canvaswrapper.imp().workaround_disable_kinetic_scrolling();

                                let current_zoom =
                                    canvaswrapper.canvas().engine_ref().camera.total_zoom();
                                zoom_begin.set(current_zoom);
                                prev_offset.set(Vector2::ZERO);
                            } else {
                                gesture.set_state(EventSequenceState::Denied);
                            }
                        }
                    ));

                self.canvas_alt_shift_drag_gesture
                    .connect_drag_update(clone!(
                        #[strong]
                        prev_offset,
                        #[weak(rename_to=canvaswrapper)]
                        obj,
                        move |_, offset_x, offset_y| {
                            let canvas = canvaswrapper.canvas();
                            let new_offset = Vector2::new(offset_x, offset_y);
                            let current_total_zoom =
                                canvaswrapper.canvas().engine_ref().camera.total_zoom();
                            // drag down zooms out, drag up zooms in
                            let new_zoom = current_total_zoom
                                * (1.0
                                    - (new_offset[1] - prev_offset.get()[1])
                                        * Camera::DRAG_ZOOM_MAGN_ZOOM_FACTOR);

                            if (Camera::ZOOM_MIN..=Camera::ZOOM_MAX).contains(&new_zoom) {
                                let viewport_center = canvas.engine_ref().camera.viewport_center();

                                let mut widget_flags = canvas.engine_mut().zoom_w_timeout(new_zoom);
                                widget_flags |= canvas
                                    .engine_mut()
                                    .camera
                                    .set_viewport_center(viewport_center);
                                widget_flags |= canvas.engine_mut().doc_expand_autoexpand();
                                canvas.emit_handle_widget_flags(widget_flags);
                            }

                            prev_offset.set(new_offset);
                        }
                    ));

                self.canvas_alt_shift_drag_gesture.connect_drag_end(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |_, _, _| {
                        // workaround for https://gitlab.gnome.org/GNOME/gtk/-/issues/187
                        canvaswrapper.imp().workaround_restore_kinetic_scrolling();

                        let widget_flags = canvaswrapper
                            .canvas()
                            .engine_mut()
                            .update_rendering_current_viewport();
                        canvaswrapper
                            .canvas()
                            .emit_handle_widget_flags(widget_flags);
                    }
                ));
            }

            {
                // Shortcut with touch two-finger long-press.
                self.touch_two_finger_long_press_gesture
                    .connect_pressed(clone!(
                        #[weak(rename_to=canvaswrapper)]
                        obj,
                        move |_gesture, _, _| {
                            let (_, widget_flags) = canvaswrapper
                                .canvas()
                                .engine_mut()
                                .handle_pressed_shortcut_key(
                                    ShortcutKey::TouchTwoFingerLongPress,
                                    Instant::now(),
                                );
                            canvaswrapper
                                .canvas()
                                .emit_handle_widget_flags(widget_flags);
                        }
                    ));
            }

            {
                // Context menu
                self.touch_long_press_gesture.connect_pressed(clone!(
                    #[weak(rename_to=canvaswrapper)]
                    obj,
                    move |_gesture, x, y| {
                        let popover = canvaswrapper.contextmenu().popover();
                        canvaswrapper
                            .imp()
                            .last_contextmenu_pos
                            .set(Some(Vector2::new(x, y)));
                        popover
                            .set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 4, 4)));
                        popover.popup();
                    }
                ));
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct RnCanvasWrapper(ObjectSubclass<imp::RnCanvasWrapper>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnCanvasWrapper {
    fn default() -> Self {
        Self::new()
    }
}

impl RnCanvasWrapper {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    #[allow(unused)]
    pub(crate) fn show_scrollbars(&self) -> bool {
        self.property::<bool>("show-scrollbars")
    }

    #[allow(unused)]
    pub(crate) fn set_show_scrollbars(&self, show_scrollbars: bool) {
        self.set_property("show-scrollbars", show_scrollbars.to_value());
    }
    #[allow(unused)]
    pub(crate) fn disable_zoom_gesture(&self) -> bool {
        self.property::<bool>("disable-zoom-gesture")
    }

    #[allow(unused)]
    pub(crate) fn set_disable_zoom_gesture(&self, disable_zoom_gesture: bool) {
        self.set_property("disable-zoom-gesture", disable_zoom_gesture);
    }

    #[allow(unused)]
    pub(crate) fn disable_rotation_gesture(&self) -> bool {
        self.property::<bool>("disable-rotation-gesture")
    }

    #[allow(unused)]
    pub(crate) fn set_disable_rotation_gesture(&self, disable_rotation_gesture: bool) {
        self.set_property("disable-rotation-gesture", disable_rotation_gesture);
    }

    #[allow(unused)]
    pub(crate) fn inertial_scrolling(&self) -> bool {
        self.property::<bool>("inertial-scrolling")
    }

    #[allow(unused)]
    pub(crate) fn set_inertial_scrolling(&self, inertial_scrolling: bool) {
        self.set_property("inertial-scrolling", inertial_scrolling);
    }

    pub(crate) fn pointer_pos(&self) -> Option<Vector2> {
        self.imp().pointer_pos.get()
    }

    pub(crate) fn last_contextmenu_pos(&self) -> Option<Vector2> {
        self.imp().last_contextmenu_pos.get()
    }

    pub(crate) fn scroller(&self) -> ScrolledWindow {
        self.imp().scroller.get()
    }

    pub(crate) fn workaround_cancel_kinetic_scrolling_for_zoom(&self) {
        self.imp().workaround_cancel_kinetic_scrolling_for_zoom();
    }

    pub(crate) fn canvas(&self) -> RnCanvas {
        self.imp().canvas.get()
    }

    pub(crate) fn contextmenu(&self) -> RnContextMenu {
        self.imp().contextmenu.get()
    }

    /// Initializes for the given appwindow. Usually `init()` is only called once,
    /// but because this widget can be moved across appwindows through tabs,
    /// this function also disconnects and replaces all existing old connections
    ///
    /// The same method of the canvas child is chained up in here.
    pub(crate) fn init_reconnect(&self, appwindow: &RnAppWindow) {
        self.imp().canvas.init_reconnect(appwindow);

        let appwindow_disable_zoom_gesture_bind = appwindow
            .bind_property("disable-zoom-gesture", self, "disable_zoom_gesture")
            .sync_create()
            .build();

        let appwindow_disable_rotation_gesture_bind = appwindow
            .bind_property("disable-rotation-gesture", self, "disable_rotation_gesture")
            .sync_create()
            .build();

        let appwindow_show_scrollbars_bind = appwindow
            .sidebar()
            .settings_panel()
            .general_show_scrollbars_row()
            .bind_property("active", self, "show-scrollbars")
            .sync_create()
            .build();

        let appwindow_inertial_scrolling_bind = appwindow
            .sidebar()
            .settings_panel()
            .general_inertial_scrolling_row()
            .bind_property("active", self, "inertial-scrolling")
            .sync_create()
            .build();

        let appwindow_righthanded_bind = appwindow
            .bind_property("righthanded", &self.scroller(), "window-placement")
            .transform_to(|_, righthanded: bool| {
                if righthanded {
                    Some(CornerType::BottomRight)
                } else {
                    Some(CornerType::BottomLeft)
                }
            })
            .sync_create()
            .build();

        let mut connections = self.imp().connections.borrow_mut();
        if let Some(old) = connections
            .appwindow_disable_zoom_gesture_bind
            .replace(appwindow_disable_zoom_gesture_bind)
        {
            old.unbind()
        }
        if let Some(old) = connections
            .appwindow_disable_rotation_gesture_bind
            .replace(appwindow_disable_rotation_gesture_bind)
        {
            old.unbind();
        }
        if let Some(old) = connections
            .appwindow_show_scrollbars_bind
            .replace(appwindow_show_scrollbars_bind)
        {
            old.unbind();
        }
        if let Some(old) = connections
            .appwindow_inertial_scrolling_bind
            .replace(appwindow_inertial_scrolling_bind)
        {
            old.unbind();
        }
        if let Some(old) = connections
            .appwindow_righthanded_bind
            .replace(appwindow_righthanded_bind)
        {
            old.unbind();
        }
    }

    /// This disconnects all connections with references to external objects,
    /// to prepare moving the widget to another appwindow.
    ///
    /// The same method of the canvas child is chained up in here.
    pub(crate) fn disconnect_connections(&self) {
        self.canvas().disconnect_connections();

        let mut connections = self.imp().connections.borrow_mut();
        if let Some(old) = connections.appwindow_disable_zoom_gesture_bind.take() {
            old.unbind();
        }
        if let Some(old) = connections.appwindow_disable_rotation_gesture_bind.take() {
            old.unbind();
        }
        if let Some(old) = connections.appwindow_show_scrollbars_bind.take() {
            old.unbind();
        }
        if let Some(old) = connections.appwindow_inertial_scrolling_bind.take() {
            old.unbind();
        }
        if let Some(old) = connections.appwindow_righthanded_bind.take() {
            old.unbind();
        }
    }

    /// When the widget is the child of a tab page, we want to connect the title, icons, ..
    ///
    /// disconnects existing connections to old tab pages.
    ///
    /// The same method of the canvas child is chained up in here.
    pub(crate) fn connect_to_tab_page(&self, page: &adw::TabPage) {
        self.canvas().connect_to_tab_page(page);
    }
}
