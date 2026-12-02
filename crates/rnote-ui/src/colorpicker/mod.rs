// Modules
mod colorpad;
mod colorsetter;

// Re-exports
pub(crate) use colorpad::RnColorPad;
pub(crate) use colorsetter::RnColorSetter;

// Imports
use crate::RnAppWindow;
use gtk4::{
    Button, ColorDialog, CompositeTemplate, Label, ScrolledWindow, ToggleButton, Widget, gdk, glib,
    glib::clone, prelude::*, subclass::prelude::*,
};
use once_cell::sync::Lazy;
use rnote_compose::{Color, color};
use rnote_engine::ext::GdkRGBAExt;
use std::cell::RefCell;
use tracing::debug;

/// Number of color swatches in one row of the colorpicker.
pub(crate) const COLORPICKER_COLOR_COLUMNS: usize = 11;
/// Number of rows in the colorpicker. Rows beyond the first are reached by scrolling.
pub(crate) const COLORPICKER_COLOR_ROWS: usize = 2;
/// Total number of color swatches.
pub(crate) const COLORPICKER_COLOR_COUNT: usize =
    COLORPICKER_COLOR_COLUMNS * COLORPICKER_COLOR_ROWS;

mod imp {
    use super::*;

    #[derive(Debug, CompositeTemplate)]
    #[template(resource = "/com/github/flxzt/rnote/ui/colorpicker.ui")]
    pub(crate) struct RnColorPicker {
        pub(crate) stroke_color: RefCell<gdk::RGBA>,
        pub(crate) fill_color: RefCell<gdk::RGBA>,
        pub(crate) color_dialog: glib::WeakRef<ColorDialog>,

        #[template_child]
        pub(crate) active_colors_box: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) stroke_color_pad: TemplateChild<RnColorPad>,
        #[template_child]
        pub(crate) fill_color_pad: TemplateChild<RnColorPad>,
        pub(crate) setters: RefCell<Vec<RnColorSetter>>,

        #[template_child]
        pub(crate) setter_scroller: TemplateChild<ScrolledWindow>,
        #[template_child]
        pub(crate) setter_rows_box: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) colordialog_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) expand_rows_button: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) active_color_label: TemplateChild<Label>,
    }

    impl Default for RnColorPicker {
        fn default() -> Self {
            Self {
                stroke_color: RefCell::new(gdk::RGBA::from_compose_color(
                    *super::STROKE_COLOR_DEFAULT,
                )),
                fill_color: RefCell::new(gdk::RGBA::from_compose_color(*super::FILL_COLOR_DEFAULT)),
                color_dialog: glib::WeakRef::new(),

                active_colors_box: TemplateChild::default(),
                stroke_color_pad: TemplateChild::default(),
                fill_color_pad: TemplateChild::default(),
                setters: RefCell::new(Vec::new()),

                setter_scroller: TemplateChild::default(),
                setter_rows_box: TemplateChild::default(),
                colordialog_button: TemplateChild::default(),
                expand_rows_button: TemplateChild::default(),
                active_color_label: TemplateChild::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnColorPicker {
        const NAME: &'static str = "RnColorPicker";
        type Type = super::RnColorPicker;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnColorPicker {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            self.setup_setters();

            self.expand_rows_button.connect_toggled(clone!(
                #[weak(rename_to=colorpicker)]
                obj,
                move |btn| {
                    let h = if btn.is_active() { 74 } else { 34 };
                    colorpicker.imp().setter_scroller.set_min_content_height(h);
                    colorpicker.imp().setter_scroller.set_max_content_height(h);
                }
            ));

            self.stroke_color_pad
                .bind_property("color", &*obj, "stroke-color")
                .sync_create()
                .bidirectional()
                .build();

            self.stroke_color_pad.connect_active_notify(clone!(
                #[weak(rename_to=colorpicker)]
                obj,
                move |_| {
                    colorpicker.deselect_setters();
                    colorpicker
                        .imp()
                        .update_color_label_string(colorpicker.stroke_color().into_compose_color());
                }
            ));

            self.fill_color_pad
                .bind_property("color", &*obj, "fill-color")
                .sync_create()
                .bidirectional()
                .build();

            self.fill_color_pad.connect_active_notify(clone!(
                #[weak(rename_to=colorpicker)]
                obj,
                move |_| {
                    colorpicker.deselect_setters();
                    colorpicker
                        .imp()
                        .update_color_label_string(colorpicker.fill_color().into_compose_color());
                }
            ));
        }

        fn dispose(&self) {
            self.dispose_template();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: Lazy<Vec<glib::ParamSpec>> = Lazy::new(|| {
                vec![
                    glib::ParamSpecBoxed::builder::<gdk::RGBA>("stroke-color").build(),
                    glib::ParamSpecBoxed::builder::<gdk::RGBA>("fill-color").build(),
                ]
            });
            PROPERTIES.as_ref()
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "stroke-color" => {
                    self.stroke_color.replace(
                        value
                            .get::<gdk::RGBA>()
                            .expect("value not of type `gdk::RGBA`"),
                    );
                }
                "fill-color" => {
                    self.fill_color.replace(
                        value
                            .get::<gdk::RGBA>()
                            .expect("value not of type `gdk::RGBA`"),
                    );
                }
                _ => panic!("invalid property name"),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "stroke-color" => self.stroke_color.borrow().to_value(),
                "fill-color" => self.fill_color.borrow().to_value(),
                _ => panic!("invalid property name"),
            }
        }
    }

    impl WidgetImpl for RnColorPicker {}

    impl RnColorPicker {
        fn setup_setters(&self) {
            let obj = self.obj();
            let rows_box = self.setter_rows_box.get();

            let mut setters = Vec::with_capacity(super::COLORPICKER_COLOR_COUNT);
            for row in 0..super::COLORPICKER_COLOR_ROWS {
                let row_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                for col in 0..super::COLORPICKER_COLOR_COLUMNS {
                    let index = row * super::COLORPICKER_COLOR_COLUMNS + col;
                    let setter = RnColorSetter::new();
                    setter.set_color(Self::default_color(index));
                    row_box.append(&setter);
                    setters.push(setter);
                }
                rows_box.append(&row_box);
            }

            // Keep exactly one setter active at a time.
            for (index, setter) in setters.iter().enumerate() {
                setter.connect_active_notify(clone!(
                    #[weak(rename_to=colorpicker)]
                    obj,
                    move |setter| {
                        if !setter.is_active() {
                            return;
                        }

                        for (other_index, other_setter) in
                            colorpicker.imp().setters.borrow().iter().enumerate()
                        {
                            if other_index != index {
                                other_setter.set_active(false);
                            }
                        }

                        // Must come after setting the other setters inactive
                        colorpicker.set_color_active_pad(setter.color());
                    }
                ));
            }

            self.setters.replace(setters);

            obj.connect_notify_local(Some("stroke-color"), move |colorpicker, _| {
                if colorpicker.stroke_color_pad_active() {
                    colorpicker
                        .imp()
                        .update_color_label_string(colorpicker.stroke_color().into_compose_color());
                }
            });

            obj.connect_notify_local(Some("fill-color"), move |colorpicker, _| {
                if colorpicker.fill_color_pad_active() {
                    colorpicker
                        .imp()
                        .update_color_label_string(colorpicker.fill_color().into_compose_color());
                }
            });
        }

        fn default_color(i: usize) -> gdk::RGBA {
            match i {
                0 => gdk::RGBA::new(0.0, 0.0, 0.0, 1.0),
                1 => gdk::RGBA::new(1.0, 1.0, 1.0, 1.0),
                2 => gdk::RGBA::new(0.0, 0.0, 0.0, 0.0),
                3 => gdk::RGBA::new(0.597, 0.753, 0.941, 1.0),
                4 => gdk::RGBA::new(0.101, 0.371, 0.703, 1.0),
                5 => gdk::RGBA::new(0.148, 0.632, 0.410, 1.0),
                6 => gdk::RGBA::new(0.957, 0.757, 0.066, 1.0),
                7 => gdk::RGBA::new(0.898, 0.378, 0.0, 1.0),
                8 => gdk::RGBA::new(0.644, 0.113, 0.175, 1.0),
                9 => gdk::RGBA::new(0.85, 0.85, 0.85, 1.0),
                10 => gdk::RGBA::new(0.55, 0.55, 0.55, 1.0),
                11 => gdk::RGBA::new(0.25, 0.25, 0.25, 1.0),
                12 => gdk::RGBA::new(0.55, 0.35, 0.75, 1.0),
                13 => gdk::RGBA::new(0.85, 0.25, 0.60, 1.0),
                14 => gdk::RGBA::new(0.10, 0.70, 0.80, 1.0),
                15 => gdk::RGBA::new(0.05, 0.55, 0.50, 1.0),
                16 => gdk::RGBA::new(0.55, 0.35, 0.20, 1.0),
                17 => gdk::RGBA::new(0.55, 0.80, 0.20, 1.0),
                18 => gdk::RGBA::new(0.10, 0.20, 0.50, 1.0),
                19 => gdk::RGBA::new(0.95, 0.55, 0.70, 1.0),
                20 => gdk::RGBA::new(0.55, 0.55, 0.15, 1.0),
                21 => gdk::RGBA::new(0.35, 0.75, 0.95, 1.0),
                _ => gdk::RGBA::new(0.0, 0.0, 0.0, 1.0),
            }
        }

        fn update_color_label_string(&self, color: Color) {
            let color_string = crate::utils::color_to_hsv_label_string(color);
            self.active_color_label.set_label(&color_string);
        }
    }
}

glib::wrapper! {
    pub(crate) struct RnColorPicker(ObjectSubclass<imp::RnColorPicker>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnColorPicker {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) static STROKE_COLOR_DEFAULT: Lazy<Color> =
    Lazy::new(|| Color::from(color::GNOME_DARKS[4]));
pub(crate) static FILL_COLOR_DEFAULT: Lazy<Color> =
    Lazy::new(|| Color::from(color::GNOME_BLUES[1]));

impl RnColorPicker {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    #[allow(unused)]
    pub(crate) fn stroke_color(&self) -> gdk::RGBA {
        self.property::<gdk::RGBA>("stroke-color")
    }

    #[allow(unused)]
    pub(crate) fn set_stroke_color(&self, color: gdk::RGBA) {
        self.set_property("stroke-color", color.to_value());
    }

    #[allow(unused)]
    pub(crate) fn fill_color(&self) -> gdk::RGBA {
        self.property::<gdk::RGBA>("fill-color")
    }

    #[allow(unused)]
    pub(crate) fn set_fill_color(&self, color: gdk::RGBA) {
        self.set_property("fill-color", color.to_value());
    }

    pub(crate) fn setters(&self) -> Vec<RnColorSetter> {
        self.imp().setters.borrow().clone()
    }

    pub(crate) fn active_color_label(&self) -> Label {
        self.imp().active_color_label.get()
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        self.imp().colordialog_button.connect_clicked(
            clone!(#[weak(rename_to=colorpicker)] self, #[weak] appwindow , move |_| {
                if colorpicker.imp().color_dialog.upgrade().is_some() {
                    // Unfortunately Gtk currently does not have API to make the dialog the active window.
                } else {
                    glib::spawn_future_local(clone!(#[weak] colorpicker, #[weak] appwindow , async move {
                        let dialog = ColorDialog::builder().modal(false).with_alpha(true).build();
                        colorpicker.imp().color_dialog.set(Some(&dialog));

                        let active_color = if colorpicker.stroke_color_pad_active() {
                            colorpicker.stroke_color()
                        } else {
                            colorpicker.fill_color()
                        };
                        match dialog.choose_rgba_future(Some(&appwindow), Some(&active_color)).await {
                            Ok(new_color) => {
                                colorpicker.set_color_active_pad(new_color);
                                colorpicker.set_color_active_setter(new_color);
                            },
                            // this reports as error if the dialog is dismissed by the user.
                            // The API is a bit odd, expected would be Result<Option<RGBA>>
                            Err(e) => debug!("Did not choose new color (Error or dialog dismissed by user), Err: {e:?}"),
                        }

                        colorpicker.imp().color_dialog.set(None);
                    }));
                }
            }),
        );
    }

    fn set_color_active_setter(&self, color: gdk::RGBA) {
        for setter in self.imp().setters.borrow().iter() {
            if setter.is_active() {
                setter.set_color(color);
                break;
            }
        }
    }

    #[allow(unused)]
    pub(crate) fn stroke_color_pad_active(&self) -> bool {
        self.imp().stroke_color_pad.is_active()
    }

    #[allow(unused)]
    pub(crate) fn fill_color_pad_active(&self) -> bool {
        self.imp().fill_color_pad.is_active()
    }

    fn set_color_active_pad(&self, color: gdk::RGBA) {
        if self.imp().stroke_color_pad.is_active() {
            self.set_stroke_color(color);
        } else if self.imp().fill_color_pad.is_active() {
            self.set_fill_color(color);
        }
    }

    pub(crate) fn deselect_setters(&self) {
        for setter in self.imp().setters.borrow().iter() {
            setter.set_active(false);
        }
    }
}
