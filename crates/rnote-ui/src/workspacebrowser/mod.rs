// Modules
mod filerow;
mod widgethelper;
mod workspaceactions;
pub(crate) mod workspacesbar;

// Re-exports
pub(crate) use filerow::RnFileRow;
pub(crate) use workspacesbar::RnWorkspacesBar;

// Imports
use crate::appwindow::RnAppWindow;
use crate::utils::{
    create_gtk_folders_filter, create_gtk_hidden_filter, create_gtk_human_numeric_sorter,
    create_gtk_import_file_filter, create_gtk_notes_filter,
};
use gtk4::EveryFilter;
use gtk4::{
    Button, CompositeTemplate, ConstantExpression, DirectoryList, FilterChange, FilterListModel,
    FlattenListModel, Grid, Label, ListHeader, ListItem, ListView, PropertyExpression,
    ScrolledWindow, Separator, SignalListItemFactory, SingleSelection, SortListModel, SorterChange,
    Widget, gdk, gio, glib, glib::clone, glib::closure, prelude::*, subclass::prelude::*,
};
use std::path::PathBuf;
use tracing::warn;

mod imp {
    use super::*;

    #[derive(Debug, CompositeTemplate)]
    #[template(resource = "/com/github/flxzt/rnote/ui/workspacebrowser.ui")]
    pub(crate) struct RnWorkspaceBrowser {
        pub(crate) action_group: gio::SimpleActionGroup,
        pub(crate) dir_list: DirectoryList,
        pub(crate) list_selection_model: SingleSelection,

        #[template_child]
        pub(crate) grid: TemplateChild<Grid>,
        #[template_child]
        pub(crate) dir_box: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) corner_filler: TemplateChild<Separator>,
        #[template_child]
        pub(crate) files_scroller: TemplateChild<ScrolledWindow>,
        #[template_child]
        pub(crate) files_listview: TemplateChild<ListView>,
        #[template_child]
        pub(crate) active_workspace_name_label: TemplateChild<Label>,
        #[template_child]
        pub(crate) active_workspace_dir_label: TemplateChild<Label>,
        #[template_child]
        pub(crate) dir_controls_dir_up_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) dir_controls_actions_box: TemplateChild<gtk4::Box>,
        #[template_child]
        pub(crate) workspacesbar: TemplateChild<RnWorkspacesBar>,
    }

    impl Default for RnWorkspaceBrowser {
        fn default() -> Self {
            let dir_list = DirectoryList::new(Some("standard::*"), None as Option<&gio::File>);
            dir_list.set_monitored(true);

            Self {
                action_group: gio::SimpleActionGroup::new(),
                dir_list,
                list_selection_model: SingleSelection::default(),

                grid: TemplateChild::<Grid>::default(),
                dir_box: TemplateChild::<gtk4::Box>::default(),
                corner_filler: TemplateChild::<Separator>::default(),
                files_scroller: TemplateChild::<ScrolledWindow>::default(),
                files_listview: TemplateChild::<ListView>::default(),
                active_workspace_name_label: TemplateChild::<Label>::default(),
                active_workspace_dir_label: TemplateChild::<Label>::default(),
                dir_controls_dir_up_button: TemplateChild::<Button>::default(),
                dir_controls_actions_box: TemplateChild::<gtk4::Box>::default(),
                workspacesbar: TemplateChild::<RnWorkspacesBar>::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnWorkspaceBrowser {
        const NAME: &'static str = "RnWorkspaceBrowser";
        type Type = super::RnWorkspaceBrowser;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnWorkspaceBrowser {
        fn constructed(&self) {
            self.parent_constructed();

            self.obj()
                .insert_action_group("workspacebrowser", Some(&self.action_group));
        }

        fn dispose(&self) {
            self.dispose_template();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RnWorkspaceBrowser {}
}

glib::wrapper! {
    pub(crate) struct RnWorkspaceBrowser(ObjectSubclass<imp::RnWorkspaceBrowser>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnWorkspaceBrowser {
    fn default() -> Self {
        Self::new()
    }
}

impl RnWorkspaceBrowser {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn grid(&self) -> Grid {
        self.imp().grid.clone()
    }

    pub(crate) fn dir_box(&self) -> gtk4::Box {
        self.imp().dir_box.clone()
    }

    pub(crate) fn corner_filler(&self) -> Separator {
        self.imp().corner_filler.clone()
    }

    pub(crate) fn files_scroller(&self) -> ScrolledWindow {
        self.imp().files_scroller.clone()
    }

    pub(crate) fn workspacesbar(&self) -> RnWorkspacesBar {
        self.imp().workspacesbar.clone()
    }

    pub(crate) fn active_workspace_name_label(&self) -> Label {
        self.imp().active_workspace_name_label.clone()
    }

    pub(crate) fn active_workspace_dir_label(&self) -> Label {
        self.imp().active_workspace_dir_label.clone()
    }

    pub(crate) fn dir_controls_actions_box(&self) -> gtk4::Box {
        self.imp().dir_controls_actions_box.clone()
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        self.imp().workspacesbar.get().init(appwindow);

        self.setup_dir_controls(appwindow);
        self.setup_files_list(appwindow);
        self.setup_actions(appwindow);
    }

    pub(crate) fn dir_list_file(&self) -> Option<gio::File> {
        self.imp().dir_list.file()
    }

    pub(crate) fn set_dir_list_file(&self, file: Option<&gio::File>) {
        self.imp().dir_list.set_file(file);
    }

    pub(crate) fn dir_list_dir(&self) -> Option<PathBuf> {
        self.imp().dir_list.file().and_then(|f| f.path())
    }

    pub(crate) fn refresh_dir_list_selected_workspace(&self) {
        if let Some(current_workspace_dir) = self
            .workspacesbar()
            .selected_workspacelistentry()
            .map(|e| PathBuf::from(e.dir()))
        {
            self.imp()
                .dir_list
                .set_file(Some(&gio::File::for_path(current_workspace_dir)));
        }
    }

    fn setup_actions(&self, appwindow: &RnAppWindow) {
        self.imp()
            .action_group
            .add_action(&workspaceactions::create_folder(self, appwindow));
        self.imp()
            .action_group
            .add_action(&workspaceactions::open_folder(self, appwindow));
    }

    fn setup_dir_controls(&self, _appwindow: &RnAppWindow) {
        self.imp().dir_controls_dir_up_button.connect_clicked(clone!(#[weak(rename_to=workspacebrowser)] self , move |_| {
            if let Some(mut dir) = workspacebrowser.workspacesbar().selected_workspacelistentry().map(|e| PathBuf::from(e.dir())) {
                // don't canonicalize on windows, because that would convert the path to one with extended length syntax
                if !cfg!(target_os = "windows") {
                    dir = match dir.canonicalize() {
                        Ok(dir) => dir,
                        Err(e) => {
                            warn!("Could not canonicalize dir {dir:?} from workspacelistentry, Err: {e:?}");
                            return;
                        }
                    };
                }
                if let Some(parent) = dir.parent().map(|p| p.to_path_buf()) {
                    workspacebrowser.workspacesbar().set_selected_workspace_dir(parent);
                } else {
                    warn!("Can't move directory up from dir {dir:?} from workspacelistentry, has no parent.");
                }
            }
        }));
    }

    fn setup_files_list(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();

        let folders_filter = create_workspacebrowser_folders_filter();
        let folders_sorter = create_gtk_human_numeric_sorter();
        let notes_filter = create_workspacebrowser_notes_filter();
        let notes_sorter = create_gtk_human_numeric_sorter();
        let import_filter = create_workspacebrowser_import_file_filter();
        let import_sorter = create_gtk_human_numeric_sorter();

        let folders_list_model = SortListModel::new(
            Some(FilterListModel::new(
                Some(imp.dir_list.clone()),
                Some(folders_filter.clone()),
            )),
            Some(folders_sorter.clone()),
        );
        let notes_list_model = SortListModel::new(
            Some(FilterListModel::new(
                Some(imp.dir_list.clone()),
                Some(notes_filter.clone()),
            )),
            Some(notes_sorter.clone()),
        );
        let files_list_model = SortListModel::new(
            Some(FilterListModel::new(
                Some(imp.dir_list.clone()),
                Some(import_filter.clone()),
            )),
            Some(import_sorter.clone()),
        );
        let combined_list = gio::ListStore::new::<SortListModel>();
        combined_list.append(&folders_list_model);
        combined_list.append(&notes_list_model);
        combined_list.append(&files_list_model);

        imp.list_selection_model
            .set_model(Some(&SingleSelection::new(Some(FlattenListModel::new(
                Some(combined_list),
            )))));

        imp.files_listview
            .get()
            .set_model(Some(&imp.list_selection_model));
        imp.files_listview
            .get()
            .set_factory(Some(&create_files_list_row_factory(appwindow)));
        imp.files_listview
            .get()
            .set_header_factory(Some(&create_files_list_header_factory(appwindow)));

        self.imp().dir_list.connect_items_changed(clone!(
            #[weak]
            folders_filter,
            #[weak]
            folders_sorter,
            #[weak]
            notes_filter,
            #[weak]
            notes_sorter,
            #[weak]
            import_filter,
            #[weak]
            import_sorter,
            move |_, _, _, _| {
                folders_filter.changed(FilterChange::Different);
                folders_sorter.changed(SorterChange::Different);
                notes_filter.changed(FilterChange::Different);
                notes_sorter.changed(SorterChange::Different);
                import_filter.changed(FilterChange::Different);
                import_sorter.changed(SorterChange::Different);
            }
        ));

        imp.files_listview.get().connect_activate(clone!(
            #[weak]
            appwindow,
            #[weak]
            folders_filter,
            #[weak]
            folders_sorter,
            #[weak]
            notes_filter,
            #[weak]
            notes_sorter,
            #[weak]
            import_filter,
            #[weak]
            import_sorter,
            move |listview, position| {
                let file_info = listview
                    .model()
                    .unwrap()
                    .item(position)
                    .unwrap()
                    .downcast::<gio::FileInfo>()
                    .unwrap();
                if let Some(input_file) = file_info.attribute_object("standard::file") {
                    glib::spawn_future_local(clone!(
                        #[weak]
                        appwindow,
                        async move {
                            appwindow
                                .open_file_w_dialogs(
                                    input_file.downcast::<gio::File>().unwrap(),
                                    None,
                                    true,
                                )
                                .await;
                        }
                    ));
                };
                folders_filter.changed(FilterChange::Different);
                folders_sorter.changed(SorterChange::Different);
                notes_filter.changed(FilterChange::Different);
                notes_sorter.changed(SorterChange::Different);
                import_filter.changed(FilterChange::Different);
                import_sorter.changed(SorterChange::Different);
            }
        ));

        self.imp().dir_list.connect_file_notify(clone!(
            #[weak(rename_to=workspacebrowser)]
            self,
            move |dir_list| {
                // Disable the dir up row when no file is set or has no parent.
                workspacebrowser
                    .imp()
                    .dir_controls_dir_up_button
                    .set_sensitive(dir_list.file().and_then(|f| f.parent()).is_some());
            }
        ));
    }

    /// Set the selected file in the files list with its position.
    pub(crate) fn files_list_set_selected(&self, position: Option<u32>) {
        self.imp()
            .list_selection_model
            .set_selected(position.unwrap_or(gtk4::INVALID_LIST_POSITION));
    }
}

fn create_files_list_row_factory(appwindow: &RnAppWindow) -> SignalListItemFactory {
    let factory = SignalListItemFactory::new();

    factory.connect_setup(clone!(
        #[weak]
        appwindow,
        move |_, list_item| {
            let list_item = list_item.downcast_ref::<ListItem>().unwrap();

            let filerow = RnFileRow::new();
            filerow.init(&appwindow);
            list_item.set_child(Some(&filerow));

            let list_item_expr = ConstantExpression::new(list_item);
            let fileinfo_expr =
                PropertyExpression::new(ListItem::static_type(), Some(&list_item_expr), "item");
            let position_expr =
                PropertyExpression::new(ListItem::static_type(), Some(&list_item_expr), "position");

            let file_expr = fileinfo_expr.chain_closure::<Option<gio::File>>(closure!(
                |_: Option<glib::Object>, fileinfo_obj: Option<glib::Object>| {
                    fileinfo_obj
                        .map(|fileinfo_obj| {
                            fileinfo_obj
                                .downcast::<gio::FileInfo>()
                                .unwrap()
                                .attribute_object("standard::file")
                                .unwrap()
                                .downcast::<gio::File>()
                                .unwrap()
                        })
                        .to_value()
                }
            ));

            let content_provider_expr =
                fileinfo_expr.chain_closure::<gdk::ContentProvider>(closure!(
                    |_: Option<glib::Object>, fileinfo_obj: Option<glib::Object>| {
                        if let Some(fileinfo_obj) = fileinfo_obj
                            && let Some(file) = fileinfo_obj
                                .downcast::<gio::FileInfo>()
                                .unwrap()
                                .attribute_object("standard::file")
                        {
                            let file = file.downcast::<gio::File>().unwrap();
                            return gdk::ContentProvider::for_value(&file.to_value());
                        }

                        gdk::ContentProvider::for_value(&None::<gio::File>.to_value())
                    }
                ));

            let icon_name_expr =
                fileinfo_expr.chain_closure::<gio::ThemedIcon>(closure!(|_: Option<
                    glib::Object,
                >,
                                                                         fileinfo_obj: Option<
                    glib::Object,
                >| {
                    if let Some(fileinfo_obj) = fileinfo_obj
                        && let Some(themed_icon) = fileinfo_obj
                            .downcast::<gio::FileInfo>()
                            .unwrap()
                            .attribute_object("standard::icon")
                    {
                        return themed_icon.downcast::<gio::ThemedIcon>().unwrap();
                    }

                    gio::ThemedIcon::from_names(&[
                        "workspace-folder-symbolic",
                        "folder-documents-symbolic",
                    ])
                }));

            let basename_expr =
                fileinfo_expr.chain_closure::<String>(closure!(|_: Option<glib::Object>,
                                                                fileinfo_obj: Option<
                    glib::Object,
                >| {
                    if let Some(fileinfo_obj) = fileinfo_obj
                        && let Some(file) = fileinfo_obj
                            .downcast::<gio::FileInfo>()
                            .unwrap()
                            .attribute_object("standard::file")
                    {
                        let file = file.downcast::<gio::File>().unwrap();
                        return String::from(
                            file.basename()
                                .expect("failed to get file.basename()")
                                .to_string_lossy(),
                        );
                    }

                    String::from("")
                }));

            file_expr.bind(&filerow, "current-file", Widget::NONE);
            position_expr.bind(&filerow, "position", Widget::NONE);
            basename_expr.bind(&filerow.file_label(), "label", Widget::NONE);
            icon_name_expr.bind(&filerow.file_image(), "gicon", Widget::NONE);
            content_provider_expr.bind(&filerow.drag_source(), "content", Widget::NONE);
        }
    ));

    factory
}

fn create_files_list_header_factory(_appwindow: &RnAppWindow) -> SignalListItemFactory {
    let factory = SignalListItemFactory::new();

    factory.connect_setup(clone!(move |_, list_header| {
        let list_header = list_header.downcast_ref::<ListHeader>().unwrap();
        let separator = Separator::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .margin_start(12)
            .margin_end(12)
            .build();
        list_header.set_child(Some(&separator));
    }));
    factory
}

fn create_workspacebrowser_folders_filter() -> EveryFilter {
    let filter = EveryFilter::new();
    filter.append(create_gtk_folders_filter());
    filter.append(create_gtk_hidden_filter());
    filter
}

fn create_workspacebrowser_notes_filter() -> EveryFilter {
    let filter = EveryFilter::new();
    filter.append(create_gtk_notes_filter());
    filter.append(create_gtk_hidden_filter());
    filter
}

fn create_workspacebrowser_import_file_filter() -> EveryFilter {
    let filter = EveryFilter::new();
    filter.append(create_gtk_import_file_filter());
    filter.append(create_gtk_hidden_filter());
    filter
}
