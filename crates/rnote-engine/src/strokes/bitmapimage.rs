// Imports
use super::resize::{ImageSizeOption, calculate_resize_ratio};
use super::{Content, CropEdges, Stroke};
use crate::Drawable;
use crate::Image;
use crate::document::Format;
use crate::engine::import::{PdfImportPageSpacing, PdfImportPrefs};
use crate::html_render::HtmlArtifactSource;
use anyhow::anyhow;
use hayro::{hayro_interpret, hayro_syntax, vello_cpu};
use kurbo::Shape;
use p2d::bounding_volume::Aabb;
use p2d::glamx::DAffine2;
use p2d::math::Vector2;
use rayon::iter::{IntoParallelIterator, ParallelIterator};
use rnote_compose::Transformable;
use rnote_compose::ext::{AabbExt, DAffine2Ext};
use rnote_compose::shapes::Rectangle;
use rnote_compose::shapes::Shapeable;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename = "bitmapimage")]
pub struct BitmapImage {
    /// The bitmap image.
    ///
    /// The bounds field of the image should not be used to determine the stroke bounds.
    /// Use rectangle.bounds() instead.
    #[serde(rename = "image")]
    pub image: Image,
    #[serde(rename = "rectangle")]
    pub rectangle: Rectangle,
    /// Optional HTML/CSS/JS source when created as an editable HTML artifact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_source: Option<HtmlArtifactSource>,
    /// Optional multi-frame animation images (first frame is `image`).
    #[serde(skip)]
    pub animation_frames: Vec<Image>,
    /// Frame rate for `animation_frames`.
    #[serde(skip)]
    pub animation_fps: u8,
}

impl Default for BitmapImage {
    fn default() -> Self {
        Self {
            image: Image::default(),
            rectangle: Rectangle::default(),
            html_source: None,
            animation_frames: Vec::new(),
            animation_fps: 15,
        }
    }
}

impl Content for BitmapImage {
    fn update_geometry(&mut self) {}
}

impl Drawable for BitmapImage {
    fn draw(&self, cx: &mut impl piet::RenderContext, _image_scale: f64) -> anyhow::Result<()> {
        let piet_image_format = piet::ImageFormat::from(self.image.memory_format);

        cx.save().map_err(|e| anyhow::anyhow!("{e:?}"))?;
        cx.transform(self.rectangle.affine.to_kurbo());

        let piet_image = cx
            .make_image(
                self.image.pixel_width as usize,
                self.image.pixel_height as usize,
                &self.image.data,
                piet_image_format,
            )
            .map_err(|e| {
                anyhow::anyhow!("Make piet image in BitmapImage draw impl failed, Err: {e:?}")
            })?;
        let dest_rect = self.rectangle.cuboid.local_aabb().to_kurbo_rect();
        cx.draw_image(&piet_image, dest_rect, piet::InterpolationMode::Bilinear);
        cx.restore().map_err(|e| anyhow::anyhow!("{e:?}"))?;

        Ok(())
    }
}

impl Shapeable for BitmapImage {
    fn bounds(&self) -> Aabb {
        self.rectangle.bounds()
    }

    fn hitboxes(&self) -> Vec<Aabb> {
        vec![self.bounds()]
    }

    fn outline_path(&self) -> kurbo::BezPath {
        self.bounds().to_kurbo_rect().to_path(0.25)
    }
}

impl Transformable for BitmapImage {
    fn translate(&mut self, offset: Vector2) {
        self.rectangle.translate(offset);
    }

    fn rotate(&mut self, angle: f64, center: Vector2) {
        self.rectangle.rotate(angle, center);
    }

    fn scale(&mut self, scale: Vector2) {
        self.rectangle.scale(scale);
    }
}

impl BitmapImage {
    pub fn from_image(
        image: Image,
        pos: Vector2,
        size_option: ImageSizeOption,
    ) -> Self {
        let initial_size = Vector2::new(image.pixel_width as f64, image.pixel_height as f64);
        let (size, resize_ratio) = match size_option {
            ImageSizeOption::RespectOriginalSize => (initial_size, 1.0f64),
            ImageSizeOption::ImposeSize(given_size) => (given_size, 1.0f64),
            ImageSizeOption::ResizeImage(resize_struct) => (
                initial_size,
                calculate_resize_ratio(resize_struct, initial_size, pos),
            ),
        };
        let mut transform = DAffine2::IDENTITY;
        transform.append_scale_mut(Vector2::splat(resize_ratio));
        transform.append_translation_mut(pos + size * resize_ratio * 0.5);
        let rectangle = Rectangle {
            cuboid: p2d::shape::Cuboid::new(size * 0.5),
            affine: transform,
        };

        Self {
            image,
            rectangle,
            ..Default::default()
        }
    }

    pub fn from_image_bytes(
        bytes: &[u8],
        pos: Vector2,
        size_option: ImageSizeOption,
    ) -> Result<Self, anyhow::Error> {
        let image = Image::try_from_encoded_bytes(bytes)?;
        Ok(Self::from_image(image, pos, size_option))
    }

    /// Returns the active frame index for animated bitmap artifacts.
    pub fn current_frame_index(&self) -> usize {
        if self.animation_frames.len() <= 1 {
            return 0;
        }
        static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let elapsed_ms = EPOCH
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_millis();
        let fps = self.animation_fps.max(1) as u128;
        ((elapsed_ms * fps) / 1000) as usize % self.animation_frames.len()
    }

    /// Builds GPU-backed `gsk::RenderNode`s for every animation frame at the current bounds.
    #[cfg(feature = "ui")]
    pub fn build_animation_rendernodes(&self) -> Vec<gtk4::gsk::RenderNode> {
        if self.animation_frames.len() <= 1 {
            return Vec::new();
        }
        self.animation_frames
            .iter()
            .filter_map(|frame| {
                let mut f = frame.clone();
                f.rectangle = self.rectangle;
                f.to_rendernode().ok()
            })
            .collect()
    }

    /// Returns a copy of this image with the given edges cropped off.
    ///
    /// The crop fractions are relative to the currently visible image.
    pub fn cropped(&self, crop_edges: CropEdges) -> Option<Self> {
        if !crop_edges.is_valid() {
            return None;
        }

        let pixel_width = self.image.pixel_width;
        let pixel_height = self.image.pixel_height;
        if pixel_width == 0 || pixel_height == 0 {
            return None;
        }

        let x = (crop_edges.left * pixel_width as f64).round() as u32;
        let y = (crop_edges.top * pixel_height as f64).round() as u32;
        let right = ((1.0 - crop_edges.right) * pixel_width as f64).round() as u32;
        let bottom = ((1.0 - crop_edges.bottom) * pixel_height as f64).round() as u32;

        let x = x.min(pixel_width - 1);
        let y = y.min(pixel_height - 1);
        let right = right.clamp(x + 1, pixel_width);
        let bottom = bottom.clamp(y + 1, pixel_height);
        let cropped_width = right - x;
        let cropped_height = bottom - y;

        let image = self.image.clone().into_imgbuf().ok()?;
        let cropped_image =
            image::imageops::crop_imm(&image, x, y, cropped_width, cropped_height).to_image();
        let new_image = Image::from(image::DynamicImage::ImageRgba8(cropped_image));

        let old_extents = self.rectangle.cuboid.half_extents * 2.0;
        let actual_left = x as f64 / pixel_width as f64;
        let actual_right = (pixel_width - right) as f64 / pixel_width as f64;
        let actual_top = y as f64 / pixel_height as f64;
        let actual_bottom = (pixel_height - bottom) as f64 / pixel_height as f64;
        let remaining = Vector2::new(
            cropped_width as f64 / pixel_width as f64,
            cropped_height as f64 / pixel_height as f64,
        );
        let local_offset = Vector2::new(
            (actual_left - actual_right) * 0.5 * old_extents[0],
            (actual_top - actual_bottom) * 0.5 * old_extents[1],
        );

        let mut rectangle = self.rectangle;
        rectangle.cuboid.half_extents = old_extents * remaining * 0.5;
        rectangle.affine = rectangle.affine * DAffine2::from_translation(local_offset);

        Some(Self {
            image: new_image,
            rectangle,
            ..Default::default()
        })
    }

    pub fn from_pdf_bytes(
        to_be_read: &[u8],
        pdf_import_prefs: PdfImportPrefs,
        insert_pos: Vector2,
        page_range: Option<Range<usize>>,
        format: &Format,
        password: Option<String>,
    ) -> Result<Vec<Self>, anyhow::Error> {
        // TODO: how to avoid this allocation without lifetime issues?
        let data = Arc::new(to_be_read.to_vec());
        let pdf = if let Some(password) = password {
            hayro_syntax::Pdf::new_with_password(data, &password)
                .map_err(|err| anyhow!("Creating Pdf instance failed, Err: {err:?}"))?
        } else {
            hayro_syntax::Pdf::new(data)
                .map_err(|err| anyhow!("Creating Pdf instance failed, Err: {err:?}"))?
        };
        let interpreter_settings = hayro_interpret::InterpreterSettings::default();
        let pages = pdf.pages();
        let page_range = page_range.unwrap_or(0..pages.len());
        let page_width = if pdf_import_prefs.adjust_document {
            format.width()
        } else {
            format.width() * (pdf_import_prefs.page_width_perc / 100.0)
        };

        // Uniform zoom based on the widest page, keeps relative page sizes.
        let selected_pages: Vec<_> = page_range
            .clone()
            .filter_map(|page_i| pages.get(page_i))
            .collect();
        if selected_pages.is_empty() {
            return Ok(vec![]);
        }
        let max_intrinsic_width = selected_pages
            .iter()
            .map(|page| page.render_dimensions().0 as f64)
            .fold(0.0f64, f64::max);
        if max_intrinsic_width <= 0.0 {
            return Err(anyhow!("PDF pages have zero intrinsic width"));
        }
        let page_zoom_fit = page_width / max_intrinsic_width;

        // Stride for OnePerDocumentPage: start each page on a document page boundary.
        let max_rendered_height = selected_pages
            .iter()
            .map(|page| page.render_dimensions().1 as f64 * page_zoom_fit)
            .fold(0.0f64, f64::max);

        let x = insert_pos[0];
        let mut y = insert_pos[1];
        let render_cache = hayro::RenderCache::new();

        // TODO: investigate if this can be parallelized with rayon's `par_iter()`
        let pngs = page_range
            .map(|page_i| {
                let page = pages
                    .get(page_i)
                    .ok_or_else(|| anyhow::anyhow!("no page at index '{page_i}"))?;
                let (intrinsic_width, intrinsic_height) = {
                    let dimensions = page.render_dimensions();
                    (dimensions.0 as f64, dimensions.1 as f64)
                };
                let width = intrinsic_width * page_zoom_fit;
                let height = intrinsic_height * page_zoom_fit;
                let render_settings = hayro::RenderSettings::default();
                let pixmap_settings = hayro::PixmapSettings {
                    x_scale: (pdf_import_prefs.bitmap_scalefactor * page_zoom_fit) as f32,
                    y_scale: (pdf_import_prefs.bitmap_scalefactor * page_zoom_fit) as f32,
                    bg_color: vello_cpu::color::AlphaColor::WHITE,
                };

                // TODO: implement drawing page borders.
                // Possibly with vello-cpu, since it already is a dependency of hayro
                let pixmap = hayro::render(
                    page,
                    &render_cache,
                    &interpreter_settings,
                    &render_settings,
                    &pixmap_settings,
                );
                let png_data = pixmap.into_png()?;

                // Center narrower pages within the import width when adjusting the document.
                let page_x = if pdf_import_prefs.adjust_document {
                    x + (page_width - width) * 0.5
                } else {
                    x
                };
                let image_pos = Vector2::new(page_x, y);
                let image_size = Vector2::new(width, height);

                y += match pdf_import_prefs.page_spacing {
                    PdfImportPageSpacing::Continuous => {
                        if pdf_import_prefs.adjust_document {
                            height
                        } else {
                            height + Stroke::IMPORT_OFFSET_DEFAULT[1] * 0.5
                        }
                    }
                    PdfImportPageSpacing::OnePerDocumentPage => {
                        if pdf_import_prefs.adjust_document {
                            max_rendered_height
                        } else {
                            format.height()
                        }
                    }
                };

                Ok((png_data, image_pos, image_size))
            })
            .collect::<anyhow::Result<Vec<(Vec<u8>, Vector2, Vector2)>>>()?;

        pngs.into_par_iter()
            .map(|(png_data, pos, size)| {
                Self::from_image_bytes(&png_data, pos, ImageSizeOption::ImposeSize(size))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strokes::CropEdges;
    use rnote_compose::shapes::Shapeable;

    fn bitmap_image(width: u32, height: u32) -> BitmapImage {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]));
        let image = Image::from(image::DynamicImage::ImageRgba8(image));
        let rectangle = Rectangle::from_half_extents(
            Vector2::new(10.0, 10.0),
            Vector2::new(width as f64 * 0.5, height as f64 * 0.5),
        );

        BitmapImage {
            image,
            rectangle,
            ..Default::default()
        }
    }

    #[test]
    fn cropped_bitmap_updates_pixels_and_bounds() {
        let bitmap = bitmap_image(4, 4);
        let cropped = bitmap
            .cropped(CropEdges::new(0.25, 0.25, 0.0, 0.0))
            .unwrap();

        assert_eq!(cropped.image.pixel_width, 2);
        assert_eq!(cropped.image.pixel_height, 4);
        assert_eq!(cropped.image.data.len(), 2 * 4 * 4);

        let bounds = cropped.bounds();
        assert!((bounds.mins[0] - 9.0).abs() < 1e-9);
        assert!((bounds.maxs[0] - 11.0).abs() < 1e-9);
        assert!((bounds.mins[1] - 8.0).abs() < 1e-9);
        assert!((bounds.maxs[1] - 12.0).abs() < 1e-9);
    }

    #[test]
    fn cropped_bitmap_offsets_asymmetric_edges() {
        let bitmap = bitmap_image(4, 4);
        let cropped = bitmap
            .cropped(CropEdges::new(0.25, 0.0, 0.0, 0.25))
            .unwrap();

        assert_eq!(cropped.image.pixel_width, 3);
        assert_eq!(cropped.image.pixel_height, 3);

        let bounds = cropped.bounds();
        // Left edge moved in by 1, bottom edge moved in by 1.
        assert!((bounds.mins[0] - 9.0).abs() < 1e-9);
        assert!((bounds.maxs[0] - 12.0).abs() < 1e-9);
        assert!((bounds.mins[1] - 8.0).abs() < 1e-9);
        assert!((bounds.maxs[1] - 11.0).abs() < 1e-9);
    }

    #[test]
    fn invalid_crop_is_rejected() {
        let bitmap = bitmap_image(4, 4);
        assert!(bitmap.cropped(CropEdges::new(0.6, 0.6, 0.0, 0.0)).is_none());
        assert!(
            bitmap
                .cropped(CropEdges::new(-0.1, 0.0, 0.0, 0.0))
                .is_none()
        );
    }
}
