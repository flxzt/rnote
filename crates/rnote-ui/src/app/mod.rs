// Modules
mod appactions;

// Imports
use crate::dialogs;
use crate::{
    RnAppMenu, RnAppWindow, RnCanvas, RnCanvasMenu, RnCanvasWrapper, RnColorPicker, RnIconPicker,
    RnMainHeader, RnOverlays, RnPenPicker, RnPensSideBar, RnSettingsPanel, RnSidebar,
    RnStrokeContentPreview, RnStrokeWidthPicker, RnUnitEntry, RnWorkspaceBrowser,
    colorpicker::RnColorPad, colorpicker::RnColorSetter, config, penssidebar::RnBrushPage,
    penssidebar::RnEraserPage, penssidebar::RnSelectorPage, penssidebar::RnShaperPage,
    penssidebar::RnToolsPage, penssidebar::RnTypewriterPage, settingspanel::RnPenShortcutRow,
    strokewidthpicker::RnStrokeWidthPreview, strokewidthpicker::RnStrokeWidthSetter,
    strokewidthpicker::StrokeWidthPreviewStyle, workspacebrowser::RnFileRow,
    workspacebrowser::RnWorkspacesBar, workspacebrowser::workspacesbar::RnWorkspaceRow,
};
use adw::subclass::prelude::AdwApplicationImpl;
use gtk4::{WindowGroup, gio, glib, glib::clone, prelude::*, subclass::prelude::*};

mod imp {
    use super::*;

    #[derive(Debug)]
    pub(crate) struct RnApp {
        pub(crate) app_settings: Option<gio::Settings>,
    }

    impl Default for RnApp {
        fn default() -> Self {
            let app_settings = gio::SettingsSchemaSource::default().and_then(|schema_source| {
                // Devel builds use an app id with a ".Devel" suffix. When their
                // schema is not installed, fall back to the release schema so
                // settings still load and persist.
                let schema = schema_source.lookup(config::APP_ID, true).or_else(|| {
                    config::APP_ID
                        .strip_suffix(".Devel")
                        .and_then(|release_app_id| schema_source.lookup(release_app_id, true))
                        .filter(|s| {
                            s.has_key("lock-pen")
                                && s.has_key("lock-eraser")
                                && s.has_key("document-config-preset")
                        })
                })?;

                Some(gio::Settings::new_full(
                    &schema,
                    None::<&gio::SettingsBackend>,
                    None,
                ))
            });

            Self { app_settings }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnApp {
        const NAME: &'static str = "RnApp";
        type Type = super::RnApp;
        type ParentType = adw::Application;
    }

    impl ObjectImpl for RnApp {}

    impl ApplicationImpl for RnApp {
        fn startup(&self) {
            let obj = self.obj();
            self.parent_startup();

            self.setup_buildables();
            obj.setup_actions();
            obj.setup_action_accels();
            crate::mcp::start_ipc_server(obj.downgrade());
        }

        fn activate(&self) {
            self.parent_activate();

            // init and show a new window
            self.new_appwindow_init_show(None);
        }

        fn open(&self, files: &[gio::File], hint: &str) {
            self.parent_open(files, hint);

            if files.is_empty() {
                return;
            }
            let files: Vec<gio::File> = files.to_vec();
            let appwindow = self
                .obj()
                .active_window()
                .and_then(|w| w.downcast::<RnAppWindow>().ok())
                .or_else(|| {
                    self.obj()
                        .windows()
                        .into_iter()
                        .find_map(|w| w.downcast::<RnAppWindow>().ok())
                });

            if let Some(appwindow) = appwindow {
                glib::spawn_future_local(clone!(
                    #[weak]
                    appwindow,
                    async move {
                        for input_file in files {
                            appwindow.open_file_w_dialogs(input_file, None, true).await;
                        }
                    }
                ));
            } else {
                self.new_appwindow_init_show(Some(files[0].clone()));
                if files.len() > 1
                    && let Some(appwindow) = self
                        .obj()
                        .windows()
                        .into_iter()
                        .find_map(|w| w.downcast::<RnAppWindow>().ok())
                {
                    let rest = files[1..].to_vec();
                    glib::spawn_future_local(clone!(
                        #[weak]
                        appwindow,
                        async move {
                            for input_file in rest {
                                appwindow.open_file_w_dialogs(input_file, None, true).await;
                            }
                        }
                    ));
                }
            }
        }
    }

    impl GtkApplicationImpl for RnApp {}

    impl AdwApplicationImpl for RnApp {}

    impl RnApp {
        /// Custom buildable Widgets need to register
        fn setup_buildables(&self) {
            RnAppWindow::static_type();
            RnOverlays::static_type();
            RnCanvasWrapper::static_type();
            RnCanvas::static_type();
            RnColorPicker::static_type();
            RnColorSetter::static_type();
            RnColorPad::static_type();
            RnCanvasMenu::static_type();
            RnSettingsPanel::static_type();
            RnAppMenu::static_type();
            RnMainHeader::static_type();
            RnPensSideBar::static_type();
            RnBrushPage::static_type();
            RnShaperPage::static_type();
            RnEraserPage::static_type();
            RnSelectorPage::static_type();
            RnTypewriterPage::static_type();
            RnToolsPage::static_type();
            RnWorkspaceBrowser::static_type();
            RnWorkspacesBar::static_type();
            RnFileRow::static_type();
            RnWorkspaceRow::static_type();
            RnUnitEntry::static_type();
            RnIconPicker::static_type();
            RnPenShortcutRow::static_type();
            RnStrokeWidthPicker::static_type();
            RnStrokeWidthSetter::static_type();
            RnStrokeWidthPreview::static_type();
            StrokeWidthPreviewStyle::static_type();
            RnStrokeContentPreview::static_type();
            RnSidebar::static_type();
            RnPenPicker::static_type();
        }

        /// Initializes and shows a new app window
        pub(crate) fn new_appwindow_init_show(&self, input_file: Option<gio::File>) {
            let appwindow = RnAppWindow::new(self.obj().upcast_ref::<gtk4::Application>());
            appwindow.init(true);
            // create a window group for each app window
            // to make modals only impact the current app
            // window.
            // See issue: https://github.com/flxzt/rnote/issues/1461
            let window_group = WindowGroup::new();
            window_group.add_window(&appwindow);

            appwindow.present();

            glib::spawn_future_local(clone!(
                #[weak]
                appwindow,
                async move {
                    // Loading in input file in the first tab, if supplied.
                    if let Some(input_file) = input_file {
                        appwindow.open_file_w_dialogs(input_file, None, false).await;
                    }
                    // Recover drafts, excluding drafts owned by currently open tabs.
                    let open_drafts: std::collections::HashSet<String> = appwindow
                        .application()
                        .map(|app| {
                            app.windows()
                                .into_iter()
                                .filter_map(|w| w.downcast::<RnAppWindow>().ok())
                                .flat_map(|win| {
                                    let pages = win.overlays().tabview().pages();
                                    (0..pages.n_items())
                                        .filter_map(move |idx| {
                                            pages
                                                .item(idx)
                                                .and_then(|o| o.downcast::<adw::TabPage>().ok())
                                                .and_then(|p| {
                                                    p.child()
                                                        .downcast::<crate::RnCanvasWrapper>()
                                                        .ok()
                                                })
                                                .map(|wrapper| wrapper.canvas().draft_file_name())
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let drafts: Vec<std::path::PathBuf> = crate::utils::find_drafts()
                        .into_iter()
                        .filter(|p| {
                            p.file_name()
                                .and_then(|n| n.to_str())
                                .is_none_or(|name| !open_drafts.contains(name))
                        })
                        .collect();
                    if !drafts.is_empty() {
                        dialogs::dialog_recover_drafts(&appwindow, drafts).await;
                    }
                }
            ));
        }

        pub(crate) fn new_appwindow_init_return_tab(&self) -> adw::TabView {
            let appwindow = RnAppWindow::new(self.obj().upcast_ref::<gtk4::Application>());
            appwindow.init(false);

            // create a window group for each app window
            // to make modals only impact the current app
            // window.
            // See issue: https://github.com/flxzt/rnote/issues/1461
            let window_group = WindowGroup::new();
            window_group.add_window(&appwindow);
            appwindow.present();

            appwindow.overlays().tabview()
        }
    }
}

glib::wrapper! {
    pub(crate) struct RnApp(ObjectSubclass<imp::RnApp>)
        @extends gio::Application, gtk4::Application, adw::Application,
        @implements gio::ActionGroup, gio::ActionMap;
}

impl Default for RnApp {
    fn default() -> Self {
        Self::new()
    }
}

impl RnApp {
    pub(crate) fn new() -> Self {
        glib::Object::builder()
            .property("application-id", config::APP_ID)
            .property("resource-base-path", config::APP_IDPATH)
            .property("flags", gio::ApplicationFlags::HANDLES_OPEN)
            .property("register-session", true)
            .build()
    }

    /// Returns the app settings, if the schema is found in the compiled gschema. If not, returns None.
    ///
    /// Callers that query the settings should implement good default fallback accordingly
    pub(crate) fn app_settings(&self) -> Option<gio::Settings> {
        self.imp().app_settings.clone()
    }

    pub(crate) fn settings_schema_found(&self) -> bool {
        self.app_settings().is_some()
    }

    pub(crate) fn new_appwindow_init_show(&self) {
        self.imp().new_appwindow_init_show(None);
    }

    pub(crate) fn new_appwindow_init_return_tab(&self) -> adw::TabView {
        self.imp().new_appwindow_init_return_tab()
    }
}
