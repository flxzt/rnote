// Imports
use crate::RnAppWindow;
use gettextrs::gettext;
use gtk4::{
    Button, CompositeTemplate, FlowBox, Image, Label, MenuButton, Picture, Popover, ScrolledWindow,
    ToggleButton, Widget, glib, glib::clone, prelude::*, subclass::prelude::*,
};
use rnote_engine::pens::pensconfig::toolsconfig::ToolStyle;
use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use tracing::error;

mod imp {
    use super::*;

    #[derive(Default, Debug, CompositeTemplate)]
    #[template(resource = "/com/github/flxzt/rnote/ui/penssidebar/toolspage.ui")]
    pub(crate) struct RnToolsPage {
        pub(crate) refreshing: std::cell::Cell<bool>,
        #[template_child]
        pub(crate) toolstyle_verticalspace_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) toolstyle_offsetcamera_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) toolstyle_zoom_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) toolstyle_laser_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) toolstyle_htmlartifact_toggle: TemplateChild<ToggleButton>,
        #[template_child]
        pub(crate) verticalspace_menubutton: TemplateChild<MenuButton>,
        #[template_child]
        pub(crate) verticalspace_popover: TemplateChild<Popover>,
        #[template_child]
        pub(crate) verticalspace_popover_close_button: TemplateChild<Button>,
        #[template_child]
        pub(crate) verticalspace_limit_movement_vertical_bordersrow: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub(crate) verticalspace_limit_movement_horizontal_bordersrow:
            TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub(crate) sticker_scrolledwindow: TemplateChild<ScrolledWindow>,
        #[template_child]
        pub(crate) sticker_flowbox: TemplateChild<FlowBox>,
        #[template_child]
        pub(crate) sticker_empty_label: TemplateChild<Label>,
        #[template_child]
        pub(crate) sticker_hint_label: TemplateChild<Label>,
        #[template_child]
        pub(crate) stickers_menubutton: TemplateChild<MenuButton>,
        #[template_child]
        pub(crate) stickers_popover: TemplateChild<Popover>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnToolsPage {
        const NAME: &'static str = "RnToolsPage";
        type Type = super::RnToolsPage;
        type ParentType = Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for RnToolsPage {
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

    impl WidgetImpl for RnToolsPage {}
}

glib::wrapper! {
    pub(crate) struct RnToolsPage(ObjectSubclass<imp::RnToolsPage>)
        @extends Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Default for RnToolsPage {
    fn default() -> Self {
        Self::new()
    }
}

impl RnToolsPage {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    #[allow(unused)]
    pub(crate) fn tool_style(&self) -> Option<ToolStyle> {
        let imp = self.imp();

        if imp.toolstyle_verticalspace_toggle.is_active() {
            Some(ToolStyle::VerticalSpace)
        } else if imp.toolstyle_offsetcamera_toggle.is_active() {
            Some(ToolStyle::OffsetCamera)
        } else if imp.toolstyle_zoom_toggle.is_active() {
            Some(ToolStyle::Zoom)
        } else if imp.toolstyle_laser_toggle.is_active() {
            Some(ToolStyle::Laser)
        } else if imp.toolstyle_htmlartifact_toggle.is_active() {
            Some(ToolStyle::HtmlArtifact)
        } else {
            None
        }
    }

    #[allow(unused)]
    pub(crate) fn verticalspace_menubutton(&self) -> MenuButton {
        self.imp().verticalspace_menubutton.get()
    }

    #[allow(unused)]
    pub(crate) fn set_tool_style(&self, style: ToolStyle) {
        let imp = self.imp();

        match style {
            ToolStyle::VerticalSpace => imp.toolstyle_verticalspace_toggle.set_active(true),
            ToolStyle::OffsetCamera => imp.toolstyle_offsetcamera_toggle.set_active(true),
            ToolStyle::Zoom => imp.toolstyle_zoom_toggle.set_active(true),
            ToolStyle::Laser => imp.toolstyle_laser_toggle.set_active(true),
            ToolStyle::HtmlArtifact => imp.toolstyle_htmlartifact_toggle.set_active(true),
        }
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        // for now doesn't do anything but for the close button later
        let verticalspace_popover = imp.verticalspace_popover.get();

        imp.toolstyle_verticalspace_toggle.connect_toggled(clone!(
            #[weak(rename_to=toolspage)]
            self,
            #[weak]
            appwindow,
            move |toggle| {
                if toolspage.imp().refreshing.get() || !toggle.is_active() {
                    return;
                }
                appwindow
                    .engine_config()
                    .write()
                    .pens_config
                    .tools_config
                    .style = ToolStyle::VerticalSpace;

                if let Some(canvas) = appwindow.active_tab_canvas() {
                    let widget_flags = canvas.engine_mut().reinstall_pen_current_style();
                    canvas.emit_handle_widget_flags(widget_flags);
                };
            }
        ));


        imp.toolstyle_offsetcamera_toggle.connect_toggled(clone!(
            #[weak(rename_to=toolspage)]
            self,
            #[weak]
            appwindow,
            move |toggle| {
                if toolspage.imp().refreshing.get() || !toggle.is_active() {
                    return;
                }
                appwindow
                    .engine_config()
                    .write()
                    .pens_config
                    .tools_config
                    .style = ToolStyle::OffsetCamera;

                if let Some(canvas) = appwindow.active_tab_canvas() {
                    let widget_flags = canvas.engine_mut().reinstall_pen_current_style();
                    canvas.emit_handle_widget_flags(widget_flags);
                };
            }
        ));


        imp.toolstyle_zoom_toggle.connect_toggled(clone!(
            #[weak(rename_to=toolspage)]
            self,
            #[weak]
            appwindow,
            move |toggle| {
                if toolspage.imp().refreshing.get() || !toggle.is_active() {
                    return;
                }
                appwindow
                    .engine_config()
                    .write()
                    .pens_config
                    .tools_config
                    .style = ToolStyle::Zoom;

                if let Some(canvas) = appwindow.active_tab_canvas() {
                    let widget_flags = canvas.engine_mut().reinstall_pen_current_style();
                    canvas.emit_handle_widget_flags(widget_flags);
                };
            }
        ));


        imp.toolstyle_laser_toggle.connect_toggled(clone!(
            #[weak(rename_to=toolspage)]
            self,
            #[weak]
            appwindow,
            move |toggle| {
                if toolspage.imp().refreshing.get() || !toggle.is_active() {
                    return;
                }
                appwindow
                    .engine_config()
                    .write()
                    .pens_config
                    .tools_config
                    .style = ToolStyle::Laser;

                if let Some(canvas) = appwindow.active_tab_canvas() {
                    let widget_flags = canvas.engine_mut().reinstall_pen_current_style();
                    canvas.emit_handle_widget_flags(widget_flags);
                };
            }
        ));


        imp.toolstyle_htmlartifact_toggle.connect_toggled(clone!(
            #[weak(rename_to=toolspage)]
            self,
            #[weak]
            appwindow,
            move |toggle| {
                if toolspage.imp().refreshing.get() || !toggle.is_active() {
                    return;
                }
                appwindow
                    .engine_config()
                    .write()
                    .pens_config
                    .tools_config
                    .style = ToolStyle::HtmlArtifact;

                if let Some(canvas) = appwindow.active_tab_canvas() {
                    let widget_flags = canvas.engine_mut().reinstall_pen_current_style();
                    canvas.emit_handle_widget_flags(widget_flags);
                };
            }
        ));

        imp.verticalspace_menubutton.connect_active_notify(clone!(
            #[weak(rename_to=toolspage)]
            self,
            move |menubutton| {
                if menubutton.is_active() {
                    toolspage.set_tool_style(ToolStyle::VerticalSpace);
                }
            }
        ));

        imp.verticalspace_popover_close_button
            .connect_clicked(clone!(
                #[weak]
                verticalspace_popover,
                move |_| {
                    verticalspace_popover.popdown();
                }
            ));

        imp.verticalspace_limit_movement_vertical_bordersrow
            .get()
            .connect_active_notify(clone!(
                #[weak]
                appwindow,
                move |row| {
                    if appwindow
                        .engine_config()
                        .read()
                        .pens_config
                        .tools_config
                        .verticalspace_tool_config
                        .limit_movement_vertical_borders
                        != row.is_active()
                    {
                        appwindow
                            .engine_config()
                            .write()
                            .pens_config
                            .tools_config
                            .verticalspace_tool_config
                            .limit_movement_vertical_borders = row.is_active();
                    }
                }
            ));
        imp.verticalspace_limit_movement_horizontal_bordersrow
            .get()
            .connect_active_notify(clone!(
                #[weak]
                appwindow,
                move |row| {
                    if appwindow
                        .engine_config()
                        .read()
                        .pens_config
                        .tools_config
                        .verticalspace_tool_config
                        .limit_movement_horizontal_borders
                        != row.is_active()
                    {
                        appwindow
                            .engine_config()
                            .write()
                            .pens_config
                            .tools_config
                            .verticalspace_tool_config
                            .limit_movement_horizontal_borders = row.is_active();
                    }
                }
            ));

        // Refresh the sticker overview whenever the popover is opened.
        imp.stickers_menubutton.connect_active_notify(clone!(
            #[weak(rename_to=toolspage)]
            self,
            #[weak]
            appwindow,
            move |menubutton| {
                if menubutton.is_active() {
                    toolspage.refresh_stickers(&appwindow);
                }
            }
        ));

        self.refresh_stickers(appwindow);
    }

    /// Reloads the sticker thumbnails from the sticker directory.
    pub(crate) fn refresh_stickers(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        let flowbox = imp.sticker_flowbox.get();
        flowbox.remove_all();

        let mut sticker_files = Vec::new();
        if let Ok(stickers_dir) = crate::env::stickers_dir()
            && let Ok(entries) = fs::read_dir(stickers_dir)
        {
            sticker_files.extend(
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| {
                        path.is_file()
                            && path.extension().and_then(|ext| ext.to_str()) == Some("json")
                    }),
            );
        }

        // Newest stickers first.
        sticker_files.sort_by_key(|path| {
            fs::metadata(path)
                .and_then(|metadata| metadata.modified())
                .ok()
        });
        sticker_files.reverse();

        for sticker_path in &sticker_files {
            let sticker_path = sticker_path.clone();
            let Some(file_name) = sticker_path
                .file_name()
                .and_then(|name| name.to_str())
                .map(ToOwned::to_owned)
            else {
                continue;
            };
            let thumbnail_path = sticker_path.with_extension("png");

            let button = Button::new();
            button.add_css_class("flat");
            button.set_size_request(76, 76);
            button.set_tooltip_text(Some(&file_name));

            if thumbnail_path.exists() {
                let picture = Picture::for_filename(&thumbnail_path);
                picture.set_content_fit(gtk4::ContentFit::Contain);
                picture.set_can_shrink(true);
                picture.set_size_request(64, 64);
                button.set_child(Some(&picture));
            } else {
                let image = Image::from_icon_name("sticker-symbolic");
                image.set_pixel_size(40);
                button.set_child(Some(&image));
            }

            // A long-press would otherwise also trigger the regular click on release.
            let suppress_click = Rc::new(Cell::new(false));

            button.connect_clicked(clone!(
                #[weak(rename_to=toolspage)]
                self,
                #[weak]
                appwindow,
                #[strong]
                suppress_click,
                move |_| {
                    if suppress_click.replace(false) {
                        return;
                    }
                    toolspage.insert_sticker(&appwindow, &file_name);
                }
            ));

            let secondary_click = gtk4::GestureClick::builder().button(3).build();
            secondary_click.connect_pressed(clone!(
                #[weak(rename_to=toolspage)]
                self,
                #[weak]
                appwindow,
                #[weak]
                button,
                #[strong]
                sticker_path,
                #[strong]
                suppress_click,
                move |gesture, _, _, _| {
                    gesture.set_state(gtk4::EventSequenceState::Claimed);
                    toolspage.show_sticker_menu(
                        &appwindow,
                        &button,
                        sticker_path.clone(),
                        suppress_click.clone(),
                    );
                }
            ));
            button.add_controller(secondary_click);

            let long_press = gtk4::GestureLongPress::new();
            long_press.connect_pressed(clone!(
                #[weak(rename_to=toolspage)]
                self,
                #[weak]
                appwindow,
                #[weak]
                button,
                #[strong]
                sticker_path,
                #[strong]
                suppress_click,
                move |gesture, _, _| {
                    gesture.set_state(gtk4::EventSequenceState::Claimed);
                    suppress_click.set(true);
                    toolspage.show_sticker_menu(
                        &appwindow,
                        &button,
                        sticker_path.clone(),
                        suppress_click.clone(),
                    );
                }
            ));
            button.add_controller(long_press);

            flowbox.append(&button);
        }

        let is_empty = sticker_files.is_empty();
        imp.sticker_scrolledwindow.set_visible(!is_empty);
        imp.sticker_hint_label.set_visible(!is_empty);
        imp.sticker_empty_label.set_visible(is_empty);
    }

    /// Shows the context menu for a saved sticker (right-click / long-press).
    fn show_sticker_menu(
        &self,
        appwindow: &RnAppWindow,
        parent: &Button,
        sticker_path: PathBuf,
        suppress_click: Rc<Cell<bool>>,
    ) {
        let popover = Popover::new();
        popover.set_has_arrow(true);
        popover.set_autohide(true);
        popover.connect_closed(clone!(
            #[strong]
            suppress_click,
            move |popover| {
                suppress_click.set(false);
                if popover.parent().is_some() {
                    popover.unparent();
                }
            }
        ));

        let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        content.set_margin_top(6);
        content.set_margin_bottom(6);
        content.set_margin_start(6);
        content.set_margin_end(6);

        let delete_button = Button::new();
        delete_button.add_css_class("flat");
        let delete_content = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        delete_content.append(&Image::from_icon_name("user-trash-symbolic"));
        let delete_label = Label::new(Some(&gettext("Delete Sticker")));
        delete_label.set_halign(gtk4::Align::Start);
        delete_label.set_hexpand(true);
        delete_content.append(&delete_label);
        delete_button.set_child(Some(&delete_content));
        content.append(&delete_button);
        popover.set_child(Some(&content));

        delete_button.connect_clicked(clone!(
            #[weak(rename_to=toolspage)]
            self,
            #[weak]
            appwindow,
            #[weak]
            popover,
            #[strong]
            sticker_path,
            move |_| {
                let thumbnail_path = sticker_path.with_extension("png");

                if let Err(e) = fs::remove_file(&sticker_path) {
                    error!(
                        "Failed to delete sticker '{}', Err: {e:?}",
                        sticker_path.display()
                    );
                    appwindow
                        .overlays()
                        .dispatch_toast_error(&gettext("Failed to delete sticker"));
                    return;
                }
                // The thumbnail is optional, so a missing file is fine.
                let _ = fs::remove_file(&thumbnail_path);

                popover.popdown();
                if popover.parent().is_some() {
                    popover.unparent();
                }
                toolspage.refresh_stickers(&appwindow);
            }
        ));

        popover.set_parent(parent);
        popover.popup();
    }

    fn insert_sticker(&self, appwindow: &RnAppWindow, file_name: &str) {
        let Some(canvas) = appwindow.active_tab_canvas() else {
            return;
        };
        let Some(content) = appwindow.load_sticker(file_name) else {
            appwindow
                .overlays()
                .dispatch_toast_error(&gettext("Failed to load sticker"));
            return;
        };
        let Some(size) = content.size() else {
            appwindow
                .overlays()
                .dispatch_toast_error(&gettext("Sticker is empty"));
            return;
        };

        // Insert the sticker centered in the current view.
        let pos = canvas.engine_ref().camera.viewport_center() - size * 0.5;
        canvas.paste_stroke_content(content, pos);
        self.imp().stickers_popover.popdown();
    }

    pub(crate) fn refresh_ui(&self, appwindow: &RnAppWindow) {
        let imp = self.imp();
        imp.refreshing.set(true);
        let tools_config = appwindow
            .engine_config()
            .read()
            .pens_config
            .tools_config
            .clone();

        self.set_tool_style(tools_config.style);

        imp.verticalspace_limit_movement_vertical_bordersrow
            .set_active(
                tools_config
                    .verticalspace_tool_config
                    .limit_movement_vertical_borders,
            );
        imp.verticalspace_limit_movement_horizontal_bordersrow
            .set_active(
                tools_config
                    .verticalspace_tool_config
                    .limit_movement_horizontal_borders,
            );
        imp.refreshing.set(false);
    }
}
