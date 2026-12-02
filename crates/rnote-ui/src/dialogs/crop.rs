// Imports
use crate::canvas::RnCanvas;
use crate::{RnAppWindow, StrokeContentPaintable};
use adw::prelude::*;
use gettextrs::gettext;
use gtk4::{Button, ContentFit, Orientation, Picture, glib, glib::clone};
use rnote_engine::engine::{LayeredStroke, StrokeContent};
use rnote_engine::store::chrono_comp::StrokeLayer;
use rnote_engine::strokes::{CropEdges, Stroke};
use std::rc::Rc;
use std::sync::Arc;

pub(crate) fn dialog_crop_image(appwindow: &RnAppWindow, canvas: &RnCanvas) {
    let Some(base_stroke) = canvas.engine_ref().selected_image_stroke() else {
        appwindow.overlays().dispatch_toast_error(&gettext(
            "Select a single image with the selection tool to crop it",
        ));
        return;
    };

    let dialog = adw::Dialog::builder()
        .title(gettext("Crop Image"))
        .content_width(460)
        .build();

    let toolbar_view = adw::ToolbarView::new();
    let headerbar = adw::HeaderBar::new();
    let cancel_button = Button::with_label(&gettext("Cancel"));
    let crop_button = Button::with_label(&gettext("Crop"));
    crop_button.add_css_class("suggested-action");
    headerbar.pack_start(&cancel_button);
    headerbar.pack_end(&crop_button);
    toolbar_view.add_top_bar(&headerbar);

    let content = gtk4::Box::new(Orientation::Vertical, 12);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);

    let preview_picture = Picture::new();
    preview_picture.set_content_fit(ContentFit::Contain);
    preview_picture.set_can_shrink(true);
    preview_picture.set_hexpand(true);
    preview_picture.set_vexpand(true);
    preview_picture.set_size_request(420, 300);
    preview_picture.add_css_class("card");

    let preview_paintable = StrokeContentPaintable::new();
    preview_paintable.set_draw_background(false);
    preview_paintable.set_draw_pattern(false);
    preview_paintable.set_paint_max_width(420.0);
    preview_paintable.set_paint_max_height(300.0);
    preview_picture.set_paintable(Some(&preview_paintable));
    content.append(&preview_picture);

    let left_row = crop_spin_row(
        &gettext("Left"),
        &gettext("Percentage cropped from the left edge"),
    );
    let right_row = crop_spin_row(
        &gettext("Right"),
        &gettext("Percentage cropped from the right edge"),
    );
    let top_row = crop_spin_row(
        &gettext("Top"),
        &gettext("Percentage cropped from the top edge"),
    );
    let bottom_row = crop_spin_row(
        &gettext("Bottom"),
        &gettext("Percentage cropped from the bottom edge"),
    );

    let crop_group = adw::PreferencesGroup::new();
    crop_group.set_title(&gettext("Crop Edges"));
    crop_group.add(&left_row);
    crop_group.add(&right_row);
    crop_group.add(&top_row);
    crop_group.add(&bottom_row);
    content.append(&crop_group);

    toolbar_view.set_content(Some(&content));
    dialog.set_child(Some(&toolbar_view));

    let preview_stroke = downscale_bitmap_for_preview(&base_stroke);
    let update_preview = {
        let base_stroke = preview_stroke;
        let preview_paintable = preview_paintable.clone();
        let crop_button = crop_button.clone();
        let left_row = left_row.downgrade();
        let right_row = right_row.downgrade();
        let top_row = top_row.downgrade();
        let bottom_row = bottom_row.downgrade();

        Rc::new(move || {
            let (Some(left_row), Some(right_row), Some(top_row), Some(bottom_row)) = (
                left_row.upgrade(),
                right_row.upgrade(),
                top_row.upgrade(),
                bottom_row.upgrade(),
            ) else {
                return;
            };

            let crop_edges = CropEdges::new(
                left_row.value() / 100.0,
                right_row.value() / 100.0,
                top_row.value() / 100.0,
                bottom_row.value() / 100.0,
            );
            let has_crop = crop_edges.left > 0.0
                || crop_edges.right > 0.0
                || crop_edges.top > 0.0
                || crop_edges.bottom > 0.0;

            crop_button.set_sensitive(crop_edges.is_valid() && has_crop);

            if crop_edges.is_valid()
                && let Some(stroke_content) = preview_stroke_content(&base_stroke, crop_edges)
            {
                preview_paintable.set_stroke_content(stroke_content);
            }
        })
    };

    for row in [&left_row, &right_row, &top_row, &bottom_row] {
        let update_preview = Rc::clone(&update_preview);
        row.connect_value_notify(move |_| update_preview());
    }
    update_preview();

    cancel_button.connect_clicked(clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));

    crop_button.connect_clicked(clone!(
        #[weak]
        dialog,
        #[weak]
        canvas,
        #[weak]
        appwindow,
        #[weak]
        left_row,
        #[weak]
        right_row,
        #[weak]
        top_row,
        #[weak]
        bottom_row,
        move |_| {
            let crop_edges = CropEdges::new(
                left_row.value() / 100.0,
                right_row.value() / 100.0,
                top_row.value() / 100.0,
                bottom_row.value() / 100.0,
            );
            if !crop_edges.is_valid() {
                return;
            }

            let cropped = canvas.engine_mut().crop_selected_image(crop_edges);
            dialog.close();

            if let Some(widget_flags) = cropped {
                canvas.emit_handle_widget_flags(widget_flags);
                appwindow.overlays().dispatch_toast_text(
                    &gettext("Cropped image"),
                    crate::overlays::TEXT_TOAST_TIMEOUT_DEFAULT,
                );
            } else {
                appwindow
                    .overlays()
                    .dispatch_toast_error(&gettext("Failed to crop image"));
            }
        }
    ));

    dialog.present(Some(appwindow));
}

fn crop_spin_row(title: &str, subtitle: &str) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(0.0, 90.0, 1.0);
    row.set_title(title);
    row.set_subtitle(subtitle);
    row
}

fn downscale_bitmap_for_preview(stroke: &Stroke) -> Stroke {
    const MAX_PREVIEW_DIM: u32 = 840;
    let Stroke::BitmapImage(bitmap) = stroke else {
        return stroke.clone();
    };

    let w = bitmap.image.pixel_width;
    let h = bitmap.image.pixel_height;
    if w <= MAX_PREVIEW_DIM && h <= MAX_PREVIEW_DIM {
        return stroke.clone();
    }

    let scale = (MAX_PREVIEW_DIM as f64 / w.max(h) as f64).min(1.0);
    let new_w = ((w as f64 * scale).round() as u32).max(1);
    let new_h = ((h as f64 * scale).round() as u32).max(1);

    if let Ok(imgbuf) = bitmap.image.clone().into_imgbuf() {
        let resized =
            image::imageops::resize(&imgbuf, new_w, new_h, image::imageops::FilterType::Triangle);
        let mut preview_bitmap = bitmap.clone();
        preview_bitmap.image = rnote_engine::Image::from(image::DynamicImage::ImageRgba8(resized));
        Stroke::BitmapImage(preview_bitmap)
    } else {
        stroke.clone()
    }
}

fn preview_stroke_content(base_stroke: &Stroke, crop_edges: CropEdges) -> Option<StrokeContent> {
    let cropped_stroke = base_stroke.cropped(crop_edges)?;
    Some(StrokeContent::default().with_strokes(vec![LayeredStroke {
        stroke: Arc::new(cropped_stroke),
        layer: StrokeLayer::Image,
    }]))
}
