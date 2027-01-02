// Imports
use p2d::math::Vector2;

/// Trait for types that can draw themselves.
pub trait Drawable {
    fn pos(&self) -> Vector2;

    fn extents(&self) -> Vector2;

    /// Draw itself to a [vello_cpu::RenderContext].
    ///
    /// This method is used for rendering in the app itself and for bitmap export.
    ///
    /// The implementers are expected to save/restore the drawing context state themselves.\
    /// `image_scale` is the scale-factor of generated images within the type.\
    /// The content itself should not be zoomed by it!
    fn draw(&self, cx: &mut vello_cpu::RenderContext, image_scale: f64) -> anyhow::Result<()>;

    /// Draw itself on a [cairo::Context].
    ///
    /// This method is used for vector-based exports like SVG and PDF.
    fn draw_to_cairo(&self, cx: &cairo::Context, image_scale: f64) -> anyhow::Result<()>;
}
