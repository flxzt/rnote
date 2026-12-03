use crate::appwindow::RnAppWindow;
use crate::canvas::RnCanvas;
use adw::prelude::*;
use gettextrs::gettext;
use gtk4::{
    Box as GtkBox, Button, CheckButton, Label, Notebook, Orientation, PolicyType,
    ScrolledWindow, SpinButton, TextView, WrapMode, glib, glib::clone,
};
use p2d::math::Vector2;
use rnote_engine::html_render::{HtmlArtifactSource, render_html_artifact};
use rnote_engine::mcp::{
    insert_rendered_stroke, prepare_update_html_graphic, replace_rendered_stroke,
    stroke_key_to_u64,
};
use rnote_engine::store::StrokeKey;
use std::cell::RefCell;

thread_local! {
    static ACTIVE_EDITOR: RefCell<Option<glib::WeakRef<adw::Window>>> = const { RefCell::new(None) };
}

const STARTER_HTML: &str = "<div class=\"card\">\n  <div class=\"orb\"></div>\n  <span>Live HTML Artifact</span>\n</div>";
const STARTER_CSS: &str = ".card {\n  width: 100%; height: 100%;\n  display: flex; align-items: center; justify-content: center; gap: 14px;\n  font-family: sans-serif; font-size: 20px; font-weight: 700; color: #f8fafc;\n  background: linear-gradient(135deg, #1e293b, #0f172a);\n  border-radius: 16px;\n}\n.orb {\n  width: 28px; height: 28px; border-radius: 50%;\n  background: #38bdf8;\n  animation: pulse 1.5s ease-in-out infinite;\n}\n@keyframes pulse {\n  0%, 100% { transform: scale(0.85); opacity: 0.7; }\n  50% { transform: scale(1.25); opacity: 1.0; }\n}";

fn make_code_editor(initial: &str) -> (ScrolledWindow, TextView) {
    let tv = TextView::new();
    tv.add_css_class("monospace");
    tv.set_wrap_mode(WrapMode::WordChar);
    tv.set_top_margin(8);
    tv.set_bottom_margin(8);
    tv.set_left_margin(8);
    tv.set_right_margin(8);
    tv.buffer().set_text(initial);

    let scroller = ScrolledWindow::new();
    scroller.set_vexpand(true);
    scroller.set_hexpand(true);
    scroller.set_policy(PolicyType::Automatic, PolicyType::Automatic);
    scroller.set_child(Some(&tv));
    (scroller, tv)
}

fn textview_text(tv: &TextView) -> String {
    let buf = tv.buffer();
    buf.text(&buf.start_iter(), &buf.end_iter(), true)
        .to_string()
}

pub(crate) fn open_artifact_editor(
    appwindow: &RnAppWindow,
    canvas: &RnCanvas,
    stroke_key: Option<StrokeKey>,
    pos: [f64; 2],
) {
    ACTIVE_EDITOR.with(|slot| {
        if let Some(prev) = slot.borrow_mut().take().and_then(|w| w.upgrade()) {
            prev.close();
        }
    });
    let (initial_source, target_pos) = {
        let Ok(engine) = canvas.try_engine_ref() else {
            return;
        };
        if let Some(key) = stroke_key
            && let Ok(spec) = prepare_update_html_graphic(
                &engine,
                stroke_key_to_u64(key),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
        {
            (
                HtmlArtifactSource {
                    html: spec.html,
                    css: spec.css,
                    js: spec.js,
                    width: spec.width,
                    height: spec.height,
                    animated: spec.animated.unwrap_or(false),
                    fps: spec.fps,
                    duration_ms: spec.duration_ms,
                },
                [spec.x, spec.y],
            )
        } else {
            (
                HtmlArtifactSource {
                    html: STARTER_HTML.to_string(),
                    css: STARTER_CSS.to_string(),
                    js: String::new(),
                    width: 400.0,
                    height: 220.0,
                    animated: true,
                    fps: 15,
                    duration_ms: 3000,
                },
                pos,
            )
        }
    };

    let title = if stroke_key.is_some() {
        gettext("Edit HTML/JS Artifact")
    } else {
        gettext("Create HTML/JS Artifact")
    };

    let window = adw::Window::builder()
        .title(&title)
        .default_width(680)
        .default_height(560)
        .transient_for(appwindow)
        .modal(false)
        .build();

    let root = GtkBox::new(Orientation::Vertical, 0);
    let header = adw::HeaderBar::new();
    let cancel_btn = Button::with_label(&gettext("Cancel"));
    let apply_btn = Button::with_label(&gettext("Apply & Render"));
    apply_btn.add_css_class("suggested-action");
    header.pack_start(&cancel_btn);
    header.pack_end(&apply_btn);
    root.append(&header);

    let notebook = Notebook::new();
    notebook.set_vexpand(true);
    let (html_scroll, html_view) = make_code_editor(&initial_source.html);
    let (css_scroll, css_view) = make_code_editor(&initial_source.css);
    let (js_scroll, js_view) = make_code_editor(&initial_source.js);
    notebook.append_page(&html_scroll, Some(&Label::new(Some("HTML"))));
    notebook.append_page(&css_scroll, Some(&Label::new(Some("CSS"))));
    notebook.append_page(&js_scroll, Some(&Label::new(Some("JavaScript"))));
    root.append(&notebook);

    let controls = GtkBox::new(Orientation::Horizontal, 8);
    controls.set_margin_top(8);
    controls.set_margin_bottom(8);
    controls.set_margin_start(10);
    controls.set_margin_end(10);

    let width_spin = SpinButton::with_range(32.0, 4096.0, 10.0);
    width_spin.set_value(initial_source.width);
    let height_spin = SpinButton::with_range(32.0, 4096.0, 10.0);
    height_spin.set_value(initial_source.height);
    let animated_check = CheckButton::with_label(&gettext("Animate"));
    animated_check.set_active(initial_source.animated);
    let fps_spin = SpinButton::with_range(1.0, 30.0, 1.0);
    fps_spin.set_value(initial_source.fps as f64);
    let dur_spin = SpinButton::with_range(250.0, 15000.0, 250.0);
    dur_spin.set_value(initial_source.duration_ms as f64);

    let status_label = Label::new(None);
    status_label.set_hexpand(true);
    status_label.set_xalign(1.0);
    status_label.add_css_class("dim-label");
    status_label.add_css_class("caption");

    controls.append(&Label::new(Some("W:")));
    controls.append(&width_spin);
    controls.append(&Label::new(Some("H:")));
    controls.append(&height_spin);
    controls.append(&animated_check);
    controls.append(&Label::new(Some("FPS:")));
    controls.append(&fps_spin);
    controls.append(&Label::new(Some("ms:")));
    controls.append(&dur_spin);
    controls.append(&status_label);
    root.append(&controls);

    window.set_content(Some(&root));

    cancel_btn.connect_clicked(clone!(
        #[weak]
        window,
        move |_| {
            window.close();
        }
    ));

    apply_btn.connect_clicked(clone!(
        #[weak]
        window,
        #[weak]
        canvas,
        #[weak]
        apply_btn,
        #[weak]
        html_view,
        #[weak]
        css_view,
        #[weak]
        js_view,
        #[weak]
        width_spin,
        #[weak]
        height_spin,
        #[weak]
        animated_check,
        #[weak]
        fps_spin,
        #[weak]
        dur_spin,
        #[weak]
        status_label,
        move |_| {
            let html = textview_text(&html_view);
            let css = textview_text(&css_view);
            let js = textview_text(&js_view);
            let width = width_spin.value();
            let height = height_spin.value();
            let animated = animated_check.is_active();
            let fps = fps_spin.value().round() as u8;
            let duration_ms = dur_spin.value().round() as u32;

            apply_btn.set_sensitive(false);
            status_label.set_text(&gettext("Rendering..."));

            let window_weak = window.downgrade();
            let canvas_weak = canvas.downgrade();
            let apply_btn_weak = apply_btn.downgrade();
            let status_label_weak = status_label.downgrade();
            glib::spawn_future_local(async move {
                let res = blocking::unblock(move || {
                    render_html_artifact(
                        &html,
                        &css,
                        &js,
                        Vector2::new(target_pos[0], target_pos[1]),
                        width,
                        height,
                        Some(animated),
                        fps,
                        duration_ms,
                    )
                })
                .await;

                if let Some(btn) = apply_btn_weak.upgrade() {
                    btn.set_sensitive(true);
                }
                let Some(window) = window_weak.upgrade() else {
                    return;
                };
                let Some(canvas) = canvas_weak.upgrade() else {
                    if let Some(lbl) = status_label_weak.upgrade() {
                        lbl.set_text("Error: canvas tab was closed");
                    }
                    return;
                };
                match res {
                    Ok(stroke) => {
                        let res = match canvas.try_engine_mut() {
                            Ok(mut engine) => {
                                if let Some(old_key) = stroke_key {
                                    replace_rendered_stroke(
                                        &mut engine,
                                        stroke_key_to_u64(old_key),
                                        stroke,
                                    )
                                } else {
                                    insert_rendered_stroke(&mut engine, stroke)
                                }
                            }
                            Err(_) => Err(anyhow::anyhow!("Canvas engine is currently busy")),
                        };
                        match res {
                            Ok((_, widget_flags)) => {
                                canvas.emit_handle_widget_flags(widget_flags);
                                window.close();
                            }
                            Err(e) => {
                                if let Some(lbl) = status_label_weak.upgrade() {
                                    lbl.set_text(&format!("Error: {e}"));
                                }
                            }
                        }
                    }
                    Err(e) => {
                        if let Some(lbl) = status_label_weak.upgrade() {
                            lbl.set_text(&format!("Error: {e}"));
                        }
                    }
                }
            });
        }
    ));

    ACTIVE_EDITOR.with(|slot| {
        *slot.borrow_mut() = Some(window.downgrade());
    });
    window.present();
}
