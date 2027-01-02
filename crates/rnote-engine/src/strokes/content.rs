// Imports
use crate::Drawable;
use crate::Image;
use kurbo::{Cap, Join, Shape, Stroke};
use p2d::bounding_volume::{Aabb, BoundingVolume};
use rnote_compose::Color;
use rnote_compose::ext::AabbExt;
use rnote_compose::{color, shapes::Shapeable};
use vello_cpu::RenderContext;

#[derive(Debug, Clone)]
/// Rendered content.
///
/// Some `Content` trait implementors only support generating image(s) for the entire content (Full).
pub enum RenderedContent {
    /// Only part of the content was rendered (for example when part of it is out of the current viewport).
    Partial { images: Vec<Image>, viewport: Aabb },
    /// All content image(s) were rendered.
    Full(Vec<Image>),
}

pub(crate) const CONTENT_HIGHLIGHT_COLOR: Color = color::GNOME_BLUES[1].with_a8(96);

/// Types that are content.
pub trait Content: Drawable + Shapeable
where
    Self: Sized,
{
    /// Update the content geometry, possibly regenerating internally stored state.
    ///
    /// Must be called whenever the stroke has been (geometrically) modified or transformed.
    fn update_geometry(&mut self);

    /// Generate bitmap images for rendering in the app.
    ///
    /// A larger `image_scale` value renders them in a higher than native resolution (usually set as the camera zoom).
    /// The bounds are not scaled by it.
    fn render_images(
        &self,
        viewport: Aabb,
        image_scale: f64,
    ) -> Result<RenderedContent, anyhow::Error> {
        let bounds = self.bounds();

        if viewport.contains(&bounds) {
            Ok(RenderedContent::Full(vec![Image::gen_with_vello(
                |cx| self.draw(cx, image_scale),
                bounds,
                image_scale,
            )?]))
        } else if let Some(intersection_viewport) = viewport.intersection(&bounds) {
            Ok(RenderedContent::Partial {
                images: vec![Image::gen_with_vello(
                    |cx| self.draw(cx, image_scale),
                    intersection_viewport,
                    image_scale,
                )?],
                viewport,
            })
        } else {
            Ok(RenderedContent::Partial {
                images: vec![],
                viewport,
            })
        }
    }

    /// Draw the content highlight. Used when indicating a selection.
    ///
    /// The implementers are expected to save/restore the drawing context state themselves.
    /// `total_zoom` is the zoom-factor of the surface that the highlight gets drawn on.
    fn draw_highlight(&self, cx: &mut RenderContext, total_zoom: f64) -> anyhow::Result<()> {
        const HIGHLIGHT_STROKE_WIDTH: f64 = 1.5;
        const DRAW_BOUNDS_THRESHOLD_AREA: f64 = 10_u32.pow(2) as f64;
        let bounds = self.bounds();
        let bez_path = self.outline_path();

        if bounds.scale(total_zoom).volume() < DRAW_BOUNDS_THRESHOLD_AREA {
            cx.set_paint(CONTENT_HIGHLIGHT_COLOR);
            cx.fill_path(&bounds.to_kurbo_rect().into_path(0.1));
        } else {
            cx.set_paint(CONTENT_HIGHLIGHT_COLOR);
            cx.set_stroke(
                Stroke::new(HIGHLIGHT_STROKE_WIDTH / total_zoom)
                    .with_join(Join::Round)
                    .with_caps(Cap::Round),
            );
            cx.stroke_path(&bez_path);
        }
        Ok(())
    }

    /// Export to encoded bitmap image (Png/Jpeg/..).
    fn export_to_bitmap_image_bytes(
        &self,
        format: image::ImageFormat,
        image_scale: f64,
    ) -> Result<Vec<u8>, anyhow::Error> {
        Image::gen_with_vello(|cx| self.draw(cx, image_scale), self.bounds(), image_scale)?
            .into_encoded_bytes(format, None)
    }
}
