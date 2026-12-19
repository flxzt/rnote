use super::super::bindings::OVERRIDES;
use super::super::registry::Accel;
use crate::boxed::AccelsBoxed;
use crate::config;
use adw::{prelude::*, subclass::prelude::*};
use gettextrs::gettext;
use gtk4::{Builder, CompositeTemplate, TemplateChild, gdk, glib, glib::clone};
use once_cell::sync::Lazy;
use std::cell::{Cell, RefCell};

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/com/github/flxzt/rnote/ui/shortcuts/capture.ui")]
    pub(crate) struct RnShortcutCaptureDialog {
        pub(crate) captured: RefCell<Option<Accel>>,
        pub(crate) id: Cell<&'static str>,
        #[template_child]
        pub(crate) prompt: TemplateChild<gtk4::Label>,
        #[template_child]
        pub(crate) capture: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) accel_label: TemplateChild<adw::ShortcutLabel>,
        #[template_child]
        pub(crate) warning: TemplateChild<gtk4::Label>,
        #[template_child]
        pub(crate) group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub(crate) add_button: TemplateChild<gtk4::Button>,
        #[template_child]
        pub(crate) replace_button: TemplateChild<gtk4::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnShortcutCaptureDialog {
        const NAME: &'static str = "RnShortcutCaptureDialog";
        type Type = super::RnShortcutCaptureDialog;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnShortcutCaptureDialog {
        fn constructed(&self) {
            self.parent_constructed();
        }

        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: Lazy<Vec<glib::subclass::Signal>> = Lazy::new(|| {
                vec![
                    glib::subclass::Signal::builder("shortcut-set")
                        .param_types([AccelsBoxed::static_type()])
                        .build(),
                ]
            });
            SIGNALS.as_ref()
        }

        fn dispose(&self) {
            self.dispose_template();
        }
    }

    impl WidgetImpl for RnShortcutCaptureDialog {}
    impl AdwDialogImpl for RnShortcutCaptureDialog {}
}

glib::wrapper! {
    pub(crate) struct RnShortcutCaptureDialog(ObjectSubclass<imp::RnShortcutCaptureDialog>)
        @extends adw::Dialog, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl RnShortcutCaptureDialog {
    pub(super) fn new(title: &str, id: &'static str) -> Self {
        let dialog: Self = glib::Object::new();
        dialog.init(title, id);
        dialog
    }

    fn init(&self, title: &str, id: &'static str) {
        self.imp().id.set(id);
        self.imp()
            .prompt
            .set_label(&gettext("Press a new shortcut for “{}”").replace("{}", title));

        for accel in OVERRIDES.accels(id) {
            self.bind_row(accel);
        }

        self.setup_handlers();

        let key_controller = gtk4::EventControllerKey::builder()
            .propagation_phase(gtk4::PropagationPhase::Capture)
            .build();
        key_controller.connect_key_pressed(clone!(
            #[weak(rename_to=dialog)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, state| dialog.handle_key(key, state)
        ));

        self.set_focusable(true);
        self.add_controller(key_controller);
    }

    fn setup_handlers(&self) {
        let imp = self.imp();

        imp.replace_button.connect_clicked(clone!(
            #[weak(rename_to=dialog)]
            self,
            move |_| {
                let Some(accel) = *dialog.imp().captured.borrow() else {
                    return;
                };

                dialog.emit_by_name::<()>("shortcut-set", &[&AccelsBoxed::from(vec![accel])]);
                dialog.close();
            }
        ));

        imp.add_button.connect_clicked(clone!(
            #[weak(rename_to=dialog)]
            self,
            move |_| {
                let Some(accel) = *dialog.imp().captured.borrow() else {
                    return;
                };

                let mut accels = OVERRIDES.accels(dialog.imp().id.get());
                if !accels.contains(&accel) {
                    accels.push(accel);
                }

                dialog.emit_by_name::<()>("shortcut-set", &[&AccelsBoxed::from(accels)]);
                dialog.bind_row(accel);

                *dialog.imp().captured.borrow_mut() = None;
                dialog.imp().warning.set_visible(false);
                dialog.imp().capture.set_visible(false);
            }
        ));
    }

    fn handle_key(&self, key: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        let modifiers = state & gtk4::accelerator_get_default_mod_mask();

        if modifiers.is_empty() && key == gdk::Key::Escape {
            self.close();
            return glib::Propagation::Stop;
        }

        let Some(accel) = Accel::from_event(key, modifiers) else {
            return glib::Propagation::Proceed;
        };

        let imp = self.imp();
        *imp.captured.borrow_mut() = Some(accel);
        imp.accel_label.set_accelerator(&accel.to_string());
        imp.capture.set_visible(true);
        imp.replace_button.set_sensitive(true);
        self.update_add_button();

        match OVERRIDES.conflict_for(imp.id.get(), &accel) {
            Some(other) => {
                imp.warning
                    .set_label(&gettext("Will replace “{}”").replace("{}", &other.title));
                imp.warning.set_visible(true);
            }
            None => imp.warning.set_visible(false),
        }

        glib::Propagation::Stop
    }

    fn bind_row(&self, accel: Accel) {
        let imp = self.imp();
        let builder = Builder::from_resource(
            (String::from(config::APP_IDPATH) + "ui/shortcuts/rows.ui").as_str(),
        );
        let row: adw::ActionRow = builder.object("binding_row").unwrap();
        let chip: adw::ShortcutLabel = builder.object("binding_row_chip").unwrap();
        let remove_button: gtk4::Button = builder.object("binding_row_remove").unwrap();

        chip.set_accelerator(&accel.to_string());
        let label = accel.label();
        row.update_property(&[gtk4::accessible::Property::Label(&label)]);

        imp.group.add(&row);
        imp.group.set_visible(true);

        let id = imp.id.get();

        remove_button.connect_clicked(clone!(
            #[weak(rename_to=dialog)]
            self,
            #[weak]
            row,
            move |_| {
                let mut accels = OVERRIDES.accels(id);
                accels.retain(|other| *other != accel);

                dialog.imp().group.remove(&row);
                dialog.imp().group.set_visible(!accels.is_empty());
                dialog.emit_by_name::<()>("shortcut-set", &[&AccelsBoxed::from(accels)]);
                dialog.update_add_button();
            }
        ));
    }

    fn update_add_button(&self) {
        let imp = self.imp();
        let in_use = OVERRIDES.accels(imp.id.get());
        imp.add_button.set_sensitive(
            imp.captured
                .borrow()
                .as_ref()
                .is_some_and(|accel| !in_use.contains(accel)),
        );
    }
}
