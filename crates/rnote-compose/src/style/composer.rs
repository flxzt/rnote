// Imports
use anyhow::Context;
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;

/// Trait for types can be composed and drawn with a style.
pub trait Composer<O>
where
    O: std::fmt::Debug + Clone,
{
    /// Bounds of the composed shape.
    fn composed_bounds(&self, options: &O) -> Aabb;

    /// Compose and draw the type to the [vello_cpu::RenderContext], applying the style options to it.
    ///
    /// This method is used for rendering in the app itself and for bitmap export.
    fn composed_draw(&self, cx: &mut vello_cpu::RenderContext, options: &O);

    /// Compose and draw the type to the [cairo::Context], applying the style options to it.
    ///
    /// This method is used for vector-based exports like SVG and PDF.
    fn composed_draw_to_cairo(
        &self,
        cx: &cairo::Context,
        options: &O,
        image_scale: f64,
    ) -> anyhow::Result<()> {
        use crate::ext::DAffine2Ext;
        use crate::utils::convert_pixmap_rgba_to_cairo_argb;
        use p2d::glamx::DAffine2;

        let bounds = self.composed_bounds(options);
        let pos = bounds.mins;
        let surface_width = (bounds.extents().x * image_scale).ceil() as u16;
        let surface_height = (bounds.extents().y * image_scale).ceil() as u16;
        let mut vello_target = vello_cpu::Pixmap::new(surface_width, surface_height);
        let mut vello_resources = vello_cpu::Resources::new();
        let mut vello_cx = vello_cpu::RenderContext::new(surface_width, surface_height);
        vello_cx.set_transform(
            (DAffine2::from_scale(Vector2::splat(image_scale)) * DAffine2::from_translation(-pos))
                .to_kurbo(),
        );
        self.composed_draw(&mut vello_cx, options);
        vello_cx.flush();
        vello_cx.render(&mut vello_target, &mut vello_resources);
        let data = convert_pixmap_rgba_to_cairo_argb(vello_target.data_as_u8_slice().to_vec());

        let mut cairo_surface = cairo::ImageSurface::create_for_data(
            data,
            cairo::Format::ARgb32,
            surface_width as i32,
            surface_height as i32,
            4 * surface_width as i32,
        )
        .context("Unable to create cairo image surface")?;
        cx.save()?;
        cx.translate(pos.x, pos.y);
        cx.scale(1. / image_scale, 1. / image_scale);
        cx.set_source_surface(&mut cairo_surface, 0., 0.)
            .context("Unable to set cairo source surface")?;
        cx.paint().context("Unable to paint cairo context")?;
        cx.restore()?;
        Ok(())
    }
}
