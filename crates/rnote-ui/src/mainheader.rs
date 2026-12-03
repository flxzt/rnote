// Imports
use crate::{appmenu::RnAppMenu, appwindow::RnAppWindow, canvasmenu::RnCanvasMenu};
use gtk4::{
    Box, CompositeTemplate, EventControllerLegacy, Label, ToggleButton, Widget, glib, prelude::*,
    subclass::prelude::*,
};

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/com/github/flxzt/rnote/ui/mainheader.ui")]
    pub(crate) struct RnMainHeader {
        #[template_child]
        pub(crate) headerbar: TemplateChild<adw::HeaderBar>,
        #[template_child]
        pub(crate) main_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub(crate) main_title_unsaved_indicator: TemplateChild<Label>,
        #[template_child]
        pub(crate) left_sidebar_reveal_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) right_sidebar_reveal_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) canvasmenu: TemplateChild<RnCanvasMenu>,
        #[template_child]
        pub(crate) appmenu: TemplateChild<RnAppMenu>,
        #[template_child]
        pub(crate) quickactions_box: TemplateChild<Box>,
        #[template_child]
        pub(crate) right_buttons_box: TemplateChild<Box>,
        #[cfg(target_os = "windows")]
        #[template_child]
        pub(crate) new_tab_button: TemplateChild<gtk4::Button>,
        #[cfg(target_os = "windows")]
        #[template_child]
        pub(crate) save_button: TemplateChild<gtk4::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnMainHeader {
        const NAME: &'static str = "RnMainHeader";
        type Type = super::RnMainHeader;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnMainHeader {
        fn constructed(&self) {
            self.parent_constructed();
        }

        fn dispose(&self) {
            self.dispose_template();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }
    impl WidgetImpl for RnMainHeader {}
}

glib::wrapper! {
    pub(crate) struct RnMainHeader(ObjectSubclass<imp::RnMainHeader>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnMainHeader {
    fn default() -> Self {
        Self::new()
    }
}

impl RnMainHeader {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn headerbar(&self) -> adw::HeaderBar {
        self.imp().headerbar.get()
    }

    pub(crate) fn main_title(&self) -> adw::WindowTitle {
        self.imp().main_title.get()
    }

    pub(crate) fn main_title_unsaved_indicator(&self) -> Label {
        self.imp().main_title_unsaved_indicator.get()
    }

    pub(crate) fn left_sidebar_reveal_toggle(&self) -> ToggleButton {
        self.imp().left_sidebar_reveal_toggle.get()
    }

    pub(crate) fn right_sidebar_reveal_toggle(&self) -> ToggleButton {
        self.imp().right_sidebar_reveal_toggle.get()
    }

    pub(crate) fn canvasmenu(&self) -> RnCanvasMenu {
        self.imp().canvasmenu.get()
    }

    pub(crate) fn appmenu(&self) -> RnAppMenu {
        self.imp().appmenu.get()
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        imp.canvasmenu.get().init(appwindow);
        imp.appmenu.get().init(appwindow);

        #[cfg(target_os = "windows")]
        {
            use adw::prelude::AdwApplicationWindowExt;
            let sidebar = appwindow.split_view();
            for (max_width, hide_buttons) in [(530.0, false), (449.0, true)] {
                // Only the last matching breakpoint is applied.
                let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
                    adw::BreakpointConditionLengthType::MaxWidth,
                    max_width,
                    adw::LengthUnit::Px,
                ));
                breakpoint.add_setter(&sidebar, "collapsed", Some(&true.to_value()));
                breakpoint.add_setter(&sidebar, "min-sidebar-width", Some(&340.0_f64.to_value()));
                if hide_buttons {
                    // These actions are also available in the app menu.
                    breakpoint.add_setter(&*imp.new_tab_button, "visible", Some(&false.to_value()));
                    breakpoint.add_setter(&*imp.save_button, "visible", Some(&false.to_value()));
                }
                appwindow.add_breakpoint(breakpoint);
            }
        }

        // add controllers to elements to prevent accidental resizes: left buttons
        let capture_left = EventControllerLegacy::builder()
            .name("capture_event_left")
            .propagation_phase(gtk4::PropagationPhase::Bubble)
            .build();

        capture_left.connect_event(|_, _| glib::Propagation::Stop);
        imp.quickactions_box.add_controller(capture_left);

        // add controllers to elements to prevent accidental resizes: right buttons
        let capture_right = EventControllerLegacy::builder()
            .name("capture_event_right")
            .propagation_phase(gtk4::PropagationPhase::Bubble)
            .build();

        capture_right.connect_event(|_, _| glib::Propagation::Stop);
        imp.right_buttons_box.add_controller(capture_right);
    }
}
