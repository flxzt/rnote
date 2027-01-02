// Imports
use crate::Drawable;
use anyhow::Context;
use core::fmt::Debug;
use image::ImageReader;
use p2d::bounding_volume::Aabb;
use p2d::glamx::DAffine2;
use p2d::math::Vector2;
use rnote_compose::Transformable;
use rnote_compose::ext::{AabbExt, DAffine2Ext};
use rnote_compose::utils::convert_pixmap_rgba_to_cairo_argb;
use serde::{Deserialize, Serialize};
use std::io::{self, Cursor};
use std::sync::Arc;
use vello_cpu::{RenderContext, peniko};

/// A bitmap image, always in pre-multiplied RGBA8 format.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename = "image")]
pub struct Image {
    /// The image data.
    ///
    /// Is serialized with base64 encoding.
    #[serde(rename = "data", with = "crate::utils::glib_bytes_base64")]
    data: glib::Bytes,
    #[serde(rename = "affine")]
    affine: DAffine2,
    /// Width of the image data.
    #[serde(rename = "pixel_width")]
    pixel_width: u32,
    /// Height of the image data.
    #[serde(rename = "pixel_height")]
    pixel_height: u32,
}

impl Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Image")
            .field("data", &"[..]")
            .field("affine", &self.affine)
            .field("pixel_width", &self.pixel_width)
            .field("pixel_height", &self.pixel_height)
            .finish()
    }
}

impl Default for Image {
    fn default() -> Self {
        Self {
            data: glib::Bytes::from_owned(Vec::new()),
            affine: DAffine2::IDENTITY,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

impl From<image::DynamicImage> for Image {
    fn from(img: image::DynamicImage) -> Self {
        let pixel_width = img.width();
        let pixel_height = img.height();
        let data = img.into_rgba8().to_vec();

        Self {
            data: glib::Bytes::from_owned(data),
            affine: DAffine2::IDENTITY,
            pixel_width,
            pixel_height,
        }
    }
}

impl Drawable for Image {
    fn pos(&self) -> Vector2 {
        self.affine.translation
    }

    fn extents(&self) -> Vector2 {
        self.bounds().extents()
    }

    /// Draw itself on a [vello_cpu::RenderContext].
    ///
    /// `image_scale` has no meaning here, because the pixmap is already provided.
    fn draw(&self, cx: &mut RenderContext, _image_scale: f64) -> anyhow::Result<()> {
        let state = cx.save_current_state();

        cx.set_transform(*cx.transform() * self.affine.to_kurbo());
        cx.set_paint(vello_cpu::Image {
            image: vello_cpu::ImageSource::Pixmap(Arc::new(self.to_vello_pixmap())),
            sampler: peniko::ImageSampler::default(),
        });
        cx.fill_rect(&kurbo::Rect::new(
            0.,
            0.,
            self.pixel_width as f64,
            self.pixel_height as f64,
        ));

        cx.restore_state(state);
        Ok(())
    }

    /// Draw itself on a [cairo::Context].
    ///
    /// `image_scale` has no meaning here, because the pixmap is already provided.
    fn draw_to_cairo(&self, cx: &cairo::Context, _image_scale: f64) -> anyhow::Result<()> {
        cx.save()?;

        let width = self.pixel_width as i32;
        let height = self.pixel_height as i32;
        let data = convert_pixmap_rgba_to_cairo_argb(self.data.to_vec());
        let mut cairo_surface = cairo::ImageSurface::create_for_data(
            data,
            cairo::Format::ARgb32,
            width,
            height,
            4 * width,
        )?;
        cx.transform(self.affine.to_cairo());
        cx.set_source_surface(&mut cairo_surface, 0., 0.)?;
        cx.paint()?;

        cx.restore()?;
        Ok(())
    }
}

impl Transformable for Image {
    fn translate(&mut self, offset: Vector2) {
        self.affine.append_translation_mut(offset)
    }

    fn rotate(&mut self, angle: f64, center: Vector2) {
        self.affine.append_rotation_wrt_center_mut(angle, center)
    }

    fn scale(&mut self, scale: Vector2) {
        self.affine.append_scale_mut(scale)
    }
}

impl Image {
    pub fn new(
        data: Vec<u8>,
        affine: DAffine2,
        pixel_width: u32,
        pixel_height: u32,
    ) -> anyhow::Result<Self> {
        if pixel_width == 0
            || pixel_height == 0
            || data.len() as u32 != 4 * pixel_width * pixel_height
        {
            return Err(anyhow::anyhow!(
                "Asserting image validity failed, invalid size or data."
            ));
        }

        Ok(Self {
            data: glib::Bytes::from_owned(data),
            affine,
            pixel_width,
            pixel_height,
        })
    }

    pub fn pixel_width(&self) -> u32 {
        self.pixel_width
    }

    pub fn pixel_height(&self) -> u32 {
        self.pixel_height
    }

    pub fn intrinsic_size(&self) -> Vector2 {
        Vector2::new(self.pixel_width as f64, self.pixel_height as f64)
    }

    pub fn bounds(&self) -> Aabb {
        self.affine
            .transform_aabb(Aabb::new(Vector2::ZERO, self.intrinsic_size()))
    }

    /// Generates an image with a provided closure that draws onto a [vello_cpu::RenderContext].
    pub fn gen_with_vello<F>(
        draw_func: F,
        mut bounds: Aabb,
        image_scale: f64,
    ) -> anyhow::Result<Self>
    where
        F: FnOnce(&mut vello_cpu::RenderContext) -> anyhow::Result<()>,
    {
        bounds.ensure_valid();
        let pixel_width = (bounds.extents().x * image_scale).ceil() as u16;
        let pixel_height = (bounds.extents().y * image_scale).ceil() as u16;
        let mut vello_target = vello_cpu::Pixmap::new(pixel_width, pixel_height);
        let mut vello_resources = vello_cpu::Resources::new();
        let mut vello_cx = RenderContext::new(pixel_width, pixel_height);

        vello_cx.set_transform(
            (DAffine2::from_scale(Vector2::splat(image_scale))
                * DAffine2::from_translation(-bounds.mins))
            .to_kurbo(),
        );
        draw_func(&mut vello_cx)?;
        vello_cx.flush();
        vello_cx.render(&mut vello_target, &mut vello_resources);

        let data: Vec<u8> = vello_target
            .take()
            .into_iter()
            .flat_map(|p| [p.r, p.g, p.b, p.a])
            .collect();
        let affine = DAffine2::from_translation(bounds.mins)
            * DAffine2::from_scale(Vector2::splat(1. / image_scale));

        Ok(Self {
            data: glib::Bytes::from_owned(data),
            affine,
            pixel_width: pixel_width as u32,
            pixel_height: pixel_height as u32,
        })
    }

    pub fn try_from_encoded_image(bytes: &[u8]) -> Result<Self, anyhow::Error> {
        let reader = ImageReader::new(io::Cursor::new(bytes)).with_guessed_format()?;

        Ok(Image::from(reader.decode()?))
    }

    pub fn try_from_cairo_surface_argb(
        mut surface: cairo::ImageSurface,
        mut bounds: Aabb,
    ) -> anyhow::Result<Self> {
        bounds.ensure_valid();
        let pixel_width = surface.width() as u32;
        let pixel_height = surface.height() as u32;
        let data = convert_cairo_argb_to_pixmap_rgba(surface.data()?.to_vec());
        let affine = DAffine2::from_translation(bounds.mins)
            * DAffine2::from_scale(
                bounds.extents() / Vector2::new(pixel_width as f64, pixel_height as f64),
            );

        Ok(Self {
            data: glib::Bytes::from_owned(data),
            affine,
            pixel_width,
            pixel_height,
        })
    }

    pub fn to_vello_pixmap(&self) -> vello_cpu::Pixmap {
        let width = self.pixel_width as u16;
        let height = self.pixel_height as u16;
        let data = self
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|d| peniko::color::PremulRgba8 {
                r: d[0],
                g: d[1],
                b: d[2],
                a: d[3],
            })
            .collect();

        vello_cpu::Pixmap::from_parts(data, width, height)
    }

    pub fn into_imgbuf(
        self,
    ) -> Result<image::ImageBuffer<image::Rgba<u8>, Vec<u8>>, anyhow::Error> {
        image::RgbaImage::from_vec(self.pixel_width, self.pixel_height, self.data.to_vec())
            .context("Creating RgbaImage from data failed")
    }

    /// Encodes the image into the provided format.
    ///
    /// When the format is `Jpeg`, the quality should be provided, but falls back to 93 if it is None.
    pub fn into_encoded_bytes(
        self,
        format: image::ImageFormat,
        quality: Option<u8>,
    ) -> Result<Vec<u8>, anyhow::Error> {
        const QUALITY_FALLBACK: u8 = 93;

        let mut bytes_buf: Cursor<Vec<u8>> = Cursor::new(Vec::new());
        let dynamic_image = image::DynamicImage::ImageRgba8(
            self.into_imgbuf()
                .context("Converting image to image::ImageBuffer failed.")?,
        );
        match format {
            image::ImageFormat::Jpeg => {
                image::codecs::jpeg::JpegEncoder::new_with_quality(
                    &mut bytes_buf,
                    quality.map(|q| q.clamp(0, 100)).unwrap_or(QUALITY_FALLBACK),
                )
                .encode_image(&dynamic_image)
                .context("Encoding dynamic image to JPEG failed.")?;
            }
            format => {
                dynamic_image
                    .write_to(&mut bytes_buf, format)
                    .context(format!(
                        "Encoding dynamic image to format '{format:?}' failed."
                    ))?;
            }
        }

        Ok(bytes_buf.into_inner())
    }

    #[cfg(feature = "ui")]
    pub fn to_memtexture(&self) -> gtk4::gdk::MemoryTexture {
        gtk4::gdk::MemoryTexture::new(
            self.pixel_width as i32,
            self.pixel_height as i32,
            gtk4::gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &self.data,
            (self.pixel_width * 4) as usize,
        )
    }

    #[cfg(feature = "ui")]
    pub fn to_rendernode(&self) -> gtk4::gsk::RenderNode {
        use crate::ext::GrapheneRectExt;
        use crate::utils::affine_to_gsk;
        use gtk4::{graphene, gsk, prelude::*};

        let memtexture = self.to_memtexture();
        let texture_node = gsk::TextureNode::new(
            &memtexture,
            &graphene::Rect::from_p2d_aabb(Aabb::new(Vector2::ZERO, self.intrinsic_size())),
        )
        .upcast();
        gsk::TransformNode::new(&texture_node, Some(&affine_to_gsk(&self.affine))).upcast()
    }

    #[cfg(feature = "ui")]
    pub fn images_to_rendernodes<'a>(
        images: impl IntoIterator<Item = &'a Self>,
    ) -> Vec<gtk4::gsk::RenderNode> {
        images.into_iter().map(|img| img.to_rendernode()).collect()
    }
}

/// Converts the pixels of a cairo `ARgb32` surface to RGBA8.
///
/// Cairo stores each pixel as a native-endian `u32` laid out as `0xAARRGGBB`,
/// so on little-endian targets the bytes in memory are `[B, G, R, A]`.
pub(super) fn convert_cairo_argb_to_pixmap_rgba(mut bytes: Vec<u8>) -> Vec<u8> {
    for px in bytes.as_chunks_mut::<4>().0 {
        let [alpha, red, green, blue] = u32::from_ne_bytes(*px).to_be_bytes();
        *px = [red, green, blue, alpha];
    }
    bytes
}
