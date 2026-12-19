mod capture;

use super::bindings::OVERRIDES;
use super::registry::{Accel, Gesture, Key, SHORTCUTS, Section, Shortcut};
use crate::boxed::AccelsBoxed;
use crate::{RnAppWindow, config};
use adw::{prelude::*, subclass::prelude::*};
use gettextrs::gettext;
use gtk4::{Builder, CompositeTemplate, TemplateChild, glib, glib::clone};
use std::cell::RefCell;

use capture::RnShortcutCaptureDialog;

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/com/github/flxzt/rnote/ui/shortcuts/shortcuts.ui")]
    pub(crate) struct RnShortcutsDialog {
        pub(super) groups: RefCell<Vec<GroupUi>>,
        #[template_child]
        pub(crate) search: TemplateChild<gtk4::SearchEntry>,
        #[template_child]
        pub(crate) content: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) empty: TemplateChild<adw::StatusPage>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnShortcutsDialog {
        const NAME: &'static str = "RnShortcutsDialog";
        type Type = super::RnShortcutsDialog;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnShortcutsDialog {
        fn constructed(&self) {
            self.parent_constructed();
        }

        fn dispose(&self) {
            self.dispose_template();
        }
    }

    impl WidgetImpl for RnShortcutsDialog {}
    impl AdwDialogImpl for RnShortcutsDialog {}
}

glib::wrapper! {
    pub(crate) struct RnShortcutsDialog(ObjectSubclass<imp::RnShortcutsDialog>)
        @extends adw::Dialog, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

pub(crate) fn open(appwindow: &RnAppWindow) {
    let dialog: RnShortcutsDialog = glib::Object::new();
    dialog.init(appwindow);
    dialog.present(Some(appwindow));
}

impl RnShortcutsDialog {
    fn init(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        let mut groups = Vec::new();
        for section in Section::ALL {
            let builder = Builder::from_resource(
                (String::from(config::APP_IDPATH) + "ui/shortcuts/rows.ui").as_str(),
            );
            let group: adw::PreferencesGroup = builder.object("group").unwrap();
            group.set_title(&section.title());

            let mut rows = Vec::new();
            for shortcut in SHORTCUTS
                .iter()
                .filter(|shortcut| shortcut.section() == section && shortcut.visible())
            {
                let row = match shortcut {
                    Shortcut::Key(key) => RowUi::key(key),
                    Shortcut::Gesture(gesture) => RowUi::gesture(gesture),
                };
                group.add(row.action_row());
                rows.push(row);
            }
            if rows.is_empty() {
                continue;
            }
            imp.content.append(&group);
            groups.push(GroupUi { group, rows });
        }
        *imp.groups.borrow_mut() = groups;

        imp.search.connect_search_changed(clone!(
            #[weak(rename_to=window)]
            self,
            move |_| window.filter()
        ));
        imp.search.connect_stop_search(clone!(
            #[weak(rename_to=window)]
            self,
            move |search| {
                if search.text().is_empty() {
                    window.close();
                } else {
                    search.set_text("");
                }
            }
        ));

        for row in imp.groups.borrow().iter().flat_map(|group| &group.rows) {
            let RowUi::Key(key_row) = row else {
                continue;
            };

            let id = key_row.id;
            let title = key_row.row.title().to_string();

            key_row.row.connect_activated(clone!(
                #[weak(rename_to=window)]
                self,
                #[weak]
                appwindow,
                move |_| {
                    let dialog = RnShortcutCaptureDialog::new(&title, id);
                    dialog.connect_local(
                        "shortcut-set",
                        false,
                        clone!(
                            #[weak]
                            window,
                            #[weak]
                            appwindow,
                            #[upgrade_or]
                            None,
                            move |values| {
                                let accels = values[1].get::<AccelsBoxed>().unwrap().inner();
                                OVERRIDES.set(&appwindow.app(), id, &accels);
                                window.refresh();
                                None
                            }
                        ),
                    );
                    dialog.present(Some(&window));
                    dialog.grab_focus();
                }
            ));

            key_row.reset.connect_clicked(clone!(
                #[weak(rename_to=window)]
                self,
                #[weak]
                appwindow,
                move |_| {
                    OVERRIDES.reset(&appwindow.app(), id);
                    window.refresh();
                }
            ));
        }

        self.filter();
    }

    fn refresh(&self) {
        {
            let mut groups = self.imp().groups.borrow_mut();
            for group in groups.iter_mut() {
                for row in &mut group.rows {
                    row.refresh();
                }
            }
        }

        self.filter();
    }

    fn filter(&self) {
        let imp = self.imp();
        let groups = imp.groups.borrow();
        let query = imp.search.text().to_lowercase();
        let mut total = 0;

        for group in groups.iter() {
            let mut visible = 0;
            for row in &group.rows {
                let matches = query.is_empty() || row.search_text().contains(&query);
                row.action_row().set_visible(matches);
                if matches {
                    visible += 1;
                }
            }
            group.group.set_visible(visible > 0);
            total += visible;
        }
        imp.empty.set_visible(total == 0);
    }
}

struct GroupUi {
    group: adw::PreferencesGroup,
    rows: Vec<RowUi>,
}

enum RowUi {
    Key(KeyRow),
    Gesture(GestureRow),
}

impl RowUi {
    fn key(key: &Key) -> Self {
        Self::Key(KeyRow::new(key))
    }

    fn gesture(gesture: &Gesture) -> Self {
        Self::Gesture(GestureRow::new(gesture))
    }

    fn action_row(&self) -> &adw::ActionRow {
        match self {
            Self::Key(row) => &row.row,
            Self::Gesture(row) => &row.row,
        }
    }

    fn search_text(&self) -> &str {
        match self {
            Self::Key(row) => &row.search_text,
            Self::Gesture(row) => &row.search_text,
        }
    }

    fn refresh(&mut self) {
        if let Self::Key(row) = self {
            row.refresh();
        }
    }
}

struct KeyRow {
    row: adw::ActionRow,
    id: &'static str,
    bindings: gtk4::Box,
    reset: gtk4::Button,
    search_text: String,
}

impl KeyRow {
    fn new(key: &Key) -> Self {
        let builder = Builder::from_resource(
            (String::from(config::APP_IDPATH) + "ui/shortcuts/rows.ui").as_str(),
        );
        let row: adw::ActionRow = builder.object("key_row").unwrap();
        row.set_title(&key.title);
        if let Some(hint) = &key.hint {
            row.set_subtitle(hint);
        }
        let bindings: gtk4::Box = builder.object("key_row_bindings").unwrap();
        let reset: gtk4::Button = builder.object("key_row_reset").unwrap();

        let mut row = Self {
            row,
            id: key.id,
            bindings,
            reset,
            search_text: String::new(),
        };
        row.refresh();
        row
    }

    fn refresh(&mut self) {
        let current = OVERRIDES.accels(self.id);
        while let Some(child) = self.bindings.first_child() {
            self.bindings.remove(&child);
        }

        // Show the first accelerator and summarize the rest as "+N"
        match current.split_first() {
            Some((first, rest)) => {
                self.bindings.append(&shortcut_label(&first.to_string()));
                if !rest.is_empty() {
                    self.bindings.append(&more_label(rest.len()));
                }
            }
            None => self.bindings.append(&shortcut_label("")),
        }

        self.reset.set_visible(OVERRIDES.is_overridden(self.id));
        self.search_text = build_search_text(&self.row, &current);
    }
}

struct GestureRow {
    row: adw::ActionRow,
    search_text: String,
}

impl GestureRow {
    fn new(gesture: &Gesture) -> Self {
        let builder = Builder::from_resource(
            (String::from(config::APP_IDPATH) + "ui/shortcuts/rows.ui").as_str(),
        );
        let row: adw::ActionRow = builder.object("gesture_row").unwrap();
        row.set_title(&gesture.title);
        if let Some(hint) = &gesture.hint {
            row.set_subtitle(hint);
        }
        let trigger: gtk4::Box = builder.object("gesture_row_trigger").unwrap();

        if let Some(modifiers) = gesture.modifiers {
            trigger.append(&shortcut_label(&modifiers.to_string()));
        }
        let pictogram = gtk4::Image::from_icon_name(gesture.icon);
        pictogram.set_pixel_size(40);
        trigger.append(&pictogram);

        let accelerators = gesture.modifiers.into_iter().collect::<Vec<_>>();
        let search_text = build_search_text(&row, &accelerators);

        Self { row, search_text }
    }
}

fn build_search_text(row: &adw::ActionRow, accelerators: &[Accel]) -> String {
    let title = row.title();
    let mut search_text = match row.subtitle() {
        Some(hint) if !hint.is_empty() => format!("{title} {hint}"),
        _ => title.to_string(),
    }
    .to_lowercase();

    for accel in accelerators {
        search_text.push(' ');
        search_text.push_str(&accel.label().to_lowercase());
    }

    search_text
}

fn shortcut_label(accel: &str) -> adw::ShortcutLabel {
    let label = adw::ShortcutLabel::new(accel);
    label.set_disabled_text(&gettext("Disabled"));
    label.set_valign(gtk4::Align::Center);
    label
}

fn more_label(count: usize) -> gtk4::Label {
    gtk4::Label::builder()
        .label(format!("+{count}"))
        .css_classes(["dim-label"])
        .valign(gtk4::Align::Center)
        .build()
}
