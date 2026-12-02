// Imports
use super::content::GeneratedContentImages;
use super::resize::{ImageSizeOption, calculate_resize_ratio};
use super::{Content, CropEdges, Stroke};
use crate::Image;
use crate::document::Format;
use crate::engine::import::{PdfImportPageSpacing, PdfImportPrefs};
use crate::html_render::HtmlArtifactSource;
use crate::svg::USVG_FONTDB;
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
use rnote_compose::shapes::Rectangle;
use rnote_compose::shapes::Shapeable;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename = "vectorimage")]
pub struct VectorImage {
    #[serde(rename = "svg_data")]
    pub svg_data: String,
    #[serde(
        rename = "intrinsic_size",
        with = "rnote_compose::serialize::glam_vector2_dp3"
    )]
    pub intrinsic_size: Vector2,
    /// Offset of the visible part inside the original Svg, in Svg coordinates.
    #[serde(
        default,
        rename = "crop_offset",
        with = "rnote_compose::serialize::glam_vector2_dp3"
    )]
    pub crop_offset: Vector2,
    #[serde(rename = "rectangle")]
    pub rectangle: Rectangle,
    /// Optional HTML/SVG source when created as an editable HTML/SVG artifact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html_source: Option<HtmlArtifactSource>,
}

impl Default for VectorImage {
    fn default() -> Self {
        Self {
            svg_data: String::default(),
            intrinsic_size: Vector2::ZERO,
            crop_offset: Vector2::ZERO,
            rectangle: Rectangle::default(),
            html_source: None,
        }
    }
}

impl Content for VectorImage {
    fn gen_svg(&self) -> Result<Svg, anyhow::Error> {
        let svg_root = svg::node::element::SVG::new()
            .set("x", -self.rectangle.cuboid.half_extents[0])
            .set("y", -self.rectangle.cuboid.half_extents[1])
            .set("width", 2.0 * self.rectangle.cuboid.half_extents[0])
            .set("height", 2.0 * self.rectangle.cuboid.half_extents[1])
            .set(
                "viewBox",
                format!(
                    "{:.3} {:.3} {:.3} {:.3}",
                    self.crop_offset[0],
                    self.crop_offset[1],
                    self.intrinsic_size[0],
                    self.intrinsic_size[1]
                ),
            )
            .set("preserveAspectRatio", "none")
            .add(svg::node::Blob::new(self.svg_data.clone()));
        let group = svg::node::element::Group::new()
            .set(
                "transform",
                self.rectangle.affine.to_svg_transform_attr_str(),
            )
            .add(svg_root);
        let svg_data = rnote_compose::utils::svg_node_to_string(&group)?;
        let svg = Svg {
            bounds: self.rectangle.bounds(),
            svg_data,
        };
        Ok(svg)
    }

    fn gen_images(
        &self,
        _viewport: Aabb,
        image_scale: f64,
    ) -> Result<GeneratedContentImages, anyhow::Error> {
        let bounds = self.bounds();
        // always generate full stroke images for vectorimages, they are too expensive to be repeatedly rendered
        Ok(GeneratedContentImages::Full(vec![Image::gen_with_piet(
            |piet_cx| self.draw(piet_cx, image_scale),
            bounds,
            image_scale,
        )?]))
    }

    fn update_geometry(&mut self) {}
}

// Because it is currently not possible to render SVGs directly with piet, the default gen_svg() implementation is
// overwritten and called in `draw()` and `draw_to_cairo()`. There the rsvg renderer is used to generate bitmap
// images. This way it is ensured that an actual Svg is generated when calling `gen_svg()`, but it is also possible to
// to be drawn to piet.
impl Drawable for VectorImage {
    fn draw(&self, cx: &mut impl piet::RenderContext, image_scale: f64) -> anyhow::Result<()> {
        let image = self.gen_svg()?.gen_image(image_scale)?;
        // image_scale does not have a meaning here
        image.draw(cx, image_scale)
    }

    fn draw_to_cairo(&self, cx: &cairo::Context, _image_scale: f64) -> anyhow::Result<()> {
        self.gen_svg()?.draw_to_cairo(cx)
    }
}

impl Shapeable for VectorImage {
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

impl Transformable for VectorImage {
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

impl VectorImage {
    /// Returns a copy of this image with the given edges cropped off.
    ///
    /// The crop fractions are relative to the currently visible image.
    pub fn cropped(&self, crop_edges: CropEdges) -> Option<Self> {
        if !crop_edges.is_valid() {
            return None;
        }
        if self.intrinsic_size[0] <= 0.0 || self.intrinsic_size[1] <= 0.0 {
            return None;
        }

        let old_extents = self.rectangle.cuboid.half_extents * 2.0;
        let remaining = Vector2::new(
            1.0 - crop_edges.left - crop_edges.right,
            1.0 - crop_edges.top - crop_edges.bottom,
        );
        let new_intrinsic_size = self.intrinsic_size * remaining;
        let new_extents = old_extents * remaining;
        if new_intrinsic_size[0] < 1.0
            || new_intrinsic_size[1] < 1.0
            || new_extents[0] < 1.0
            || new_extents[1] < 1.0
        {
            return None;
        }
        let local_offset = Vector2::new(
            (crop_edges.left - crop_edges.right) * 0.5 * old_extents[0],
            (crop_edges.top - crop_edges.bottom) * 0.5 * old_extents[1],
        );

        let mut rectangle = self.rectangle;
        rectangle.cuboid.half_extents = new_extents * 0.5;
        rectangle.affine = rectangle.affine * DAffine2::from_translation(local_offset);

        Some(Self {
            svg_data: self.svg_data.clone(),
            intrinsic_size: new_intrinsic_size,
            crop_offset: self.crop_offset
                + Vector2::new(
                    crop_edges.left * self.intrinsic_size[0],
                    crop_edges.top * self.intrinsic_size[1],
                ),
            rectangle,
            html_source: None,
        })
    }

    pub fn from_svg_str(
        svg_data: &str,
        pos: Vector2,
        size_option: ImageSizeOption,
    ) -> Result<Self, anyhow::Error> {
        const COORDINATES_PREC: u8 = 3;
        const TRANSFORMS_PREC: u8 = 8;

        let xml_options = usvg::WriteOptions {
            id_prefix: Some(rnote_compose::utils::svg_random_id_prefix()),
            preserve_text: true,
            coordinates_precision: COORDINATES_PREC,
            transforms_precision: TRANSFORMS_PREC,
            use_single_quote: false,
            indent: xmlwriter::Indent::None,
            attributes_indent: xmlwriter::Indent::None,
        };
        let svg_tree = usvg::Tree::from_str(
            svg_data,
            &usvg::Options {
                fontdb: Arc::clone(&USVG_FONTDB),
                ..Default::default()
            },
        )?;

        let intrinsic_size = Vector2::new(
            svg_tree.size().width() as f64,
            svg_tree.size().height() as f64,
        );
        let svg_data = svg_tree.to_string(&xml_options);

        let mut affine = DAffine2::IDENTITY;
        let rectangle = match size_option {
            ImageSizeOption::RespectOriginalSize => {
                // Size not given : use the intrinsic size
                affine.append_translation_mut(pos + intrinsic_size * 0.5);
                Rectangle {
                    cuboid: p2d::shape::Cuboid::new(intrinsic_size * 0.5),
                    affine,
                }
            }
            ImageSizeOption::ImposeSize(given_size) => {
                // Size given : use the given size
                affine.append_translation_mut(pos + given_size * 0.5);
                Rectangle {
                    cuboid: p2d::shape::Cuboid::new(given_size * 0.5),
                    affine,
                }
            }
            ImageSizeOption::ResizeImage(resize_struct) => {
                // Resize : calculate the ratio
                let resize_ratio = calculate_resize_ratio(resize_struct, intrinsic_size, pos);
                affine.append_translation_mut(pos + intrinsic_size * resize_ratio * 0.5);
                Rectangle {
                    cuboid: p2d::shape::Cuboid::new(intrinsic_size * resize_ratio * 0.5),
                    affine,
                }
            }
        };

        Ok(Self {
            svg_data,
            intrinsic_size,
            crop_offset: Vector2::ZERO,
            rectangle,
            html_source: None,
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
                let bounds = Aabb::new(
                    Vector2::new(page_x, y),
                    Vector2::new(page_x + width, y + height),
                );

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
                let svg_data = hayro_svg::convert(
                    page,
                    &render_cache,
                    &interpreter_settings,
                    &render_settings,
                );
                let svg = Svg { svg_data, bounds };

                Some(svg)
            })
            .collect::<Vec<Svg>>();

        svgs.into_par_iter()
            .map(|svg| {
                Self::from_svg_str(
                    svg.svg_data.as_str(),
                    svg.bounds.mins,
                    ImageSizeOption::ImposeSize(svg.bounds.extents()),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strokes::CropEdges;
    use rnote_compose::shapes::Shapeable;

    fn vector_image() -> VectorImage {
        VectorImage::from_svg_str(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="4"><rect width="8" height="4" fill="red"/></svg>"#,
            Vector2::new(10.0, 10.0),
            ImageSizeOption::RespectOriginalSize,
        )
        .unwrap()
    }

    #[test]
    fn cropped_vector_image_updates_viewbox_and_bounds() {
        let image = vector_image();
        let cropped = image.cropped(CropEdges::new(0.25, 0.25, 0.0, 0.0)).unwrap();

        assert!((cropped.crop_offset[0] - 2.0).abs() < 1e-9);
        assert!((cropped.crop_offset[1] - 0.0).abs() < 1e-9);
        assert!((cropped.intrinsic_size[0] - 4.0).abs() < 1e-9);
        assert!((cropped.intrinsic_size[1] - 4.0).abs() < 1e-9);

        let bounds = cropped.bounds();
        assert!((bounds.mins[0] - 12.0).abs() < 1e-9);
        assert!((bounds.maxs[0] - 16.0).abs() < 1e-9);
        assert!((bounds.mins[1] - 10.0).abs() < 1e-9);
        assert!((bounds.maxs[1] - 14.0).abs() < 1e-9);

        let svg = cropped.gen_svg().unwrap();
        assert!(svg.svg_data.contains("viewBox=\"2.000 0.000 4.000 4.000\""));
    }

    #[test]
    fn repeated_vector_crop_accumulates_offset() {
        let image = vector_image();
        let once = image.cropped(CropEdges::new(0.25, 0.0, 0.0, 0.0)).unwrap();
        let twice = once.cropped(CropEdges::new(0.25, 0.0, 0.0, 0.0)).unwrap();

        assert!((twice.crop_offset[0] - 3.5).abs() < 1e-9);
        assert!((twice.intrinsic_size[0] - 4.5).abs() < 1e-9);
    }

    #[test]
    fn vector_image_serde_defaults_crop_offset() {
        let image = vector_image();
        let mut value = serde_json::to_value(&image).unwrap();
        value.as_object_mut().unwrap().remove("crop_offset");

        let deserialized: VectorImage = serde_json::from_value(value).unwrap();
        assert_eq!(deserialized.crop_offset, Vector2::ZERO);
    }
}
