// Imports
use super::content::RenderedContent;
use super::resize::ImageSizeOption;
use super::{Content, Stroke};
use crate::Image;
use crate::document::Format;
use crate::engine::import::{PdfImportPageSpacing, PdfImportPrefs};
use crate::strokes::resize::calculate_resize_ratio;
use crate::svg::{USVG_FONTDB, svg_random_id_prefix};
use crate::{Drawable, Svg};
use anyhow::anyhow;
use hayro::{hayro_interpret, hayro_syntax};
use kurbo::Shape;
use p2d::bounding_volume::Aabb;
use p2d::glamx::DAffine2;
use p2d::math::Vector2;
use rayon::iter::{IntoParallelIterator, ParallelIterator};
use rnote_compose::Transformable;
use rnote_compose::ext::{AabbExt, DAffine2Ext};
use rnote_compose::shapes::Shapeable;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::sync::Arc;
use vello_cpu::RenderContext;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename = "vectorimage")]
pub struct VectorImage {
    #[serde(rename = "svg_text", alias = "svg_data")]
    pub svg_text: String,
    #[serde(
        rename = "intrinsic_size",
        with = "rnote_compose::serialize::glam_vector2_dp3"
    )]
    pub intrinsic_size: Vector2,
    #[serde(rename = "affine")]
    pub affine: DAffine2,
}

impl Default for VectorImage {
    fn default() -> Self {
        Self {
            svg_text: String::default(),
            intrinsic_size: Vector2::ZERO,
            affine: DAffine2::IDENTITY,
        }
    }
}

impl Content for VectorImage {
    fn render_images(
        &self,
        _viewport: Aabb,
        image_scale: f64,
    ) -> Result<RenderedContent, anyhow::Error> {
        let bounds = self.bounds();
        // always generate full stroke images for vectorimages, they are too expensive to be repeatedly rendered
        Ok(RenderedContent::Full(vec![Image::gen_with_vello(
            |cx| self.draw(cx, image_scale),
            bounds,
            image_scale,
        )?]))
    }

    fn update_geometry(&mut self) {}
}

impl Drawable for VectorImage {
    fn pos(&self) -> Vector2 {
        self.affine.translation
    }

    fn extents(&self) -> Vector2 {
        self.bounds().extents()
    }

    fn draw(&self, cx: &mut RenderContext, image_scale: f64) -> anyhow::Result<()> {
        let state = cx.save_current_state();

        cx.set_transform(*cx.transform() * self.affine.to_kurbo());
        Svg::new(self.svg_text.clone(), self.intrinsic_size).draw(cx, image_scale)?;

        cx.restore_state(state);
        Ok(())
    }

    fn draw_to_cairo(&self, cx: &cairo::Context, image_scale: f64) -> anyhow::Result<()> {
        cx.save()?;

        cx.transform(self.affine.to_cairo());
        Svg::new(self.svg_text.clone(), self.intrinsic_size).draw_to_cairo(cx, image_scale)?;

        cx.restore()?;
        Ok(())
    }
}

impl Shapeable for VectorImage {
    fn bounds(&self) -> Aabb {
        self.affine
            .transform_aabb(Aabb::new(Vector2::ZERO, self.intrinsic_size))
    }

    fn hitboxes(&self) -> Vec<Aabb> {
        vec![self.bounds()]
    }

    fn outline_path(&self) -> kurbo::BezPath {
        self.bounds().to_kurbo_rect().into_path(0.1)
    }
}

impl Transformable for VectorImage {
    fn translate(&mut self, offset: Vector2) {
        self.affine.append_translation_mut(offset);
    }

    fn rotate(&mut self, angle: f64, center: Vector2) {
        self.affine.append_rotation_wrt_center_mut(angle, center);
    }

    fn scale(&mut self, scale: Vector2) {
        self.affine.append_scale_mut(scale);
    }
}

impl VectorImage {
    pub fn from_svg_str(
        text: &str,
        pos: Vector2,
        size_option: ImageSizeOption,
    ) -> Result<Self, anyhow::Error> {
        const COORDINATES_PREC: u8 = 3;
        const TRANSFORMS_PREC: u8 = 8;

        let xml_options = usvg::WriteOptions {
            id_prefix: Some(svg_random_id_prefix()),
            preserve_text: true,
            coordinates_precision: COORDINATES_PREC,
            transforms_precision: TRANSFORMS_PREC,
            use_single_quote: false,
            indent: xmlwriter::Indent::None,
            attributes_indent: xmlwriter::Indent::None,
        };
        let svg_tree = usvg::Tree::from_str(
            text,
            &usvg::Options {
                fontdb: Arc::clone(&USVG_FONTDB),
                image_href_resolver: usvg::ImageHrefResolver {
                    resolve_string: Box::new(|_, _| None),
                    ..Default::default()
                },
                ..Default::default()
            },
        )?;
        let intrinsic_size = Vector2::new(
            svg_tree.size().width() as f64,
            svg_tree.size().height() as f64,
        );
        let svg_text = svg_tree.to_string(&xml_options);
        let affine = match size_option {
            ImageSizeOption::RespectOriginalSize => {
                // Size not given : use the intrinsic size
                DAffine2::from_translation(pos)
            }
            ImageSizeOption::ImposeSize(given_size) => {
                // Size given : use the given size
                let scale = given_size / intrinsic_size;
                DAffine2::from_translation(pos) * DAffine2::from_scale(scale)
            }
            ImageSizeOption::ResizeImage(constraints) => {
                let ratio = calculate_resize_ratio(constraints, intrinsic_size, pos);
                DAffine2::from_translation(pos) * DAffine2::from_scale(Vector2::splat(ratio))
            }
        };

        Ok(Self {
            svg_text,
            intrinsic_size,
            affine,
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
        let render_settings = hayro_svg::SvgRenderSettings {
            bg_color: [255, 255, 255, 255],
        };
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
        let render_cache = hayro_svg::RenderCache::new();

        // TODO: investigate if this can be parallelized with rayon's `par_iter()`
        let svgs = page_range
            .filter_map(|page_i| {
                let page = pages.get(page_i)?;
                let (intrinsic_width, intrinsic_height) = {
                    let dimensions = page.render_dimensions();
                    (dimensions.0 as f64, dimensions.1 as f64)
                };
                let width = intrinsic_width * page_zoom_fit;
                let height = intrinsic_height * page_zoom_fit;
                // Center narrower pages within the import width when adjusting the document.
                let page_x = if pdf_import_prefs.adjust_document {
                    x + (page_width - width) * 0.5
                } else {
                    x
                };
                let pos = Vector2::new(page_x, y);
                let size = Vector2::new(width, height);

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
                let svg_text = hayro_svg::convert(
                    page,
                    &render_cache,
                    &interpreter_settings,
                    &render_settings,
                );

                Some((Svg::new(svg_text, size), pos))
            })
            .collect::<Vec<(Svg, Vector2)>>();

        svgs.into_par_iter()
            .map(|(svg, pos)| {
                Self::from_svg_str(svg.text(), pos, ImageSizeOption::ImposeSize(svg.size()))
            })
            .collect()
    }
}
