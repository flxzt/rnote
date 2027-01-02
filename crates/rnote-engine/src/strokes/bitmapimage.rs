// Imports
use super::resize::ImageSizeOption;
use super::{Content, Stroke};
use crate::Drawable;
use crate::Image;
use crate::document::Format;
use crate::engine::import::{PdfImportPageSpacing, PdfImportPrefs};
use crate::strokes::resize::calculate_resize_ratio;
use anyhow::anyhow;
use hayro::{hayro_interpret, hayro_syntax};
use kurbo::Shape;
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use rayon::iter::{IntoParallelIterator, ParallelIterator};
use rnote_compose::Transformable;
use rnote_compose::ext::AabbExt;
use rnote_compose::shapes::Shapeable;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::sync::Arc;
use vello_cpu::RenderContext;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename = "bitmapimage")]
pub struct BitmapImage {
    /// The bitmap image.
    #[serde(rename = "image")]
    image: Image,
}

impl Default for BitmapImage {
    fn default() -> Self {
        Self {
            image: Image::default(),
        }
    }
}

impl Content for BitmapImage {
    fn update_geometry(&mut self) {}
}

impl Drawable for BitmapImage {
    fn pos(&self) -> Vector2 {
        self.image.pos()
    }

    fn extents(&self) -> Vector2 {
        self.image.extents()
    }

    fn draw(&self, cx: &mut RenderContext, image_scale: f64) -> anyhow::Result<()> {
        self.image.draw(cx, image_scale)
    }

    fn draw_to_cairo(&self, cx: &cairo::Context, image_scale: f64) -> anyhow::Result<()> {
        self.image.draw_to_cairo(cx, image_scale)
    }
}

impl Shapeable for BitmapImage {
    fn bounds(&self) -> Aabb {
        self.image.bounds()
    }

    fn hitboxes(&self) -> Vec<Aabb> {
        vec![self.image.bounds()]
    }

    fn outline_path(&self) -> kurbo::BezPath {
        self.image.bounds().to_kurbo_rect().into_path(0.1)
    }
}

impl Transformable for BitmapImage {
    fn translate(&mut self, offset: Vector2) {
        self.image.translate(offset);
    }

    fn rotate(&mut self, angle: f64, center: Vector2) {
        self.image.rotate(angle, center);
    }

    fn scale(&mut self, scale: Vector2) {
        self.image.scale(scale);
    }
}

impl BitmapImage {
    pub fn new(image: Image) -> Self {
        Self { image }
    }

    pub fn from_image_bytes(
        bytes: &[u8],
        pos: Vector2,
        size_option: ImageSizeOption,
    ) -> Result<Self, anyhow::Error> {
        let mut image = Image::try_from_encoded_image(bytes)?;
        let intrinsic_size = Vector2::new(image.pixel_width() as f64, image.pixel_height() as f64);
        let scale: Vector2 = match size_option {
            ImageSizeOption::RespectOriginalSize => Vector2::ONE,
            ImageSizeOption::ImposeSize(given_size) => given_size / intrinsic_size,
            ImageSizeOption::ResizeImage(constraints) => {
                Vector2::splat(calculate_resize_ratio(constraints, intrinsic_size, pos))
            }
        };
        image.scale(scale);
        image.translate(pos);

        Ok(Self { image })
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
