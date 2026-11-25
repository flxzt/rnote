use adw::{
    gdk::{self, prelude::TextureExtManual},
    glib::{self},
};
use gtk4::cairo;
use gtk4::prelude::*;
use rnote_engine::{Engine, pens::PenStyle};

use crate::config;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorToolIndicator {
    Brush,
    Shaper,
    Typewriter,
    Eraser,
    Selector,
    Tools,
}

impl CursorToolIndicator {
    pub(crate) fn from_engine(engine: &Engine) -> Self {
        let style = engine.current_pen_style_w_override();
        match style {
            PenStyle::Brush => Self::Brush,
            PenStyle::Shaper => Self::Shaper,
            PenStyle::Typewriter => Self::Typewriter,
            PenStyle::Eraser => Self::Eraser,
            PenStyle::Selector => Self::Selector,
            PenStyle::Tools => Self::Tools,
        }
    }

    // maps variant to svg
    fn icon_name(self) -> String {
        match self {
            CursorToolIndicator::Brush => PenStyle::icon_name(PenStyle::Brush),
            CursorToolIndicator::Shaper => PenStyle::icon_name(PenStyle::Shaper),
            CursorToolIndicator::Typewriter => PenStyle::icon_name(PenStyle::Typewriter),
            CursorToolIndicator::Eraser => PenStyle::icon_name(PenStyle::Eraser),
            CursorToolIndicator::Selector => PenStyle::icon_name(PenStyle::Selector),
            CursorToolIndicator::Tools => PenStyle::icon_name(PenStyle::Tools),
        }
    }
}

pub(crate) fn build_tool_cursor(
    base_cursor_icon_name: &str,
    tool: CursorToolIndicator,
) -> gdk::Cursor {
    let base_texture = gdk::Texture::from_resource(&format!(
        "{}icons/scalable/actions/{}.svg",
        config::APP_IDPATH,
        base_cursor_icon_name
    ));
    let tool_indicator = gdk::Texture::from_resource(&format!(
        "{}icons/scalable/actions/{}.svg",
        config::APP_IDPATH,
        tool.icon_name()
    ));

    gdk::Cursor::from_texture(
        &combine_cursor_textures(&base_texture, &tool_indicator),
        32,
        32,
        gdk::Cursor::from_name("default", None).as_ref(),
    )
}

fn combine_cursor_textures(
    base_cursor: &gdk::Texture,
    tool_indicator: &gdk::Texture,
) -> gdk::Texture {
    overlay_textures(base_cursor, tool_indicator, 40., 40., 0.8)
        .unwrap()
        .into()
}

fn overlay_textures(
    base: &gdk::Texture,
    overlay: &gdk::Texture,
    offset_x: f64,
    offset_y: f64,
    opacity: f64,
) -> anyhow::Result<gdk::MemoryTexture> {
    let base_surface = texture_to_surface(base)?;
    let overlay_surface = texture_to_surface(overlay)?;

    let width = base.width();
    let height = base.height();

    let mut target = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)?;
    let cr = cairo::Context::new(&target)?;

    cr.set_source_surface(&base_surface, 0.0, 0.0)?;
    cr.paint()?;

    cr.save()?;
    cr.translate(offset_x, offset_y);
    cr.set_source_surface(&overlay_surface, 0.0, 0.0)?;
    cr.paint_with_alpha(opacity)?;
    cr.restore()?;

    drop(cr);
    target.flush();

    let stride = target.stride() as usize;
    let bytes = {
        let data = target.data()?;
        glib::Bytes::from(&*data)
    };

    let result = gdk::MemoryTexture::new(
        width,
        height,
        gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &bytes,
        stride,
    );

    Ok(result)
}

fn texture_to_surface(texture: &gdk::Texture) -> Result<cairo::ImageSurface, cairo::Error> {
    let width = texture.width();
    let height = texture.height();

    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)?;
    let stride = surface.stride() as usize;

    {
        let mut data = surface.data().map_err(|_| cairo::Error::SurfaceFinished)?;
        texture.download(&mut data, stride);
    }

    surface.mark_dirty();
    Ok(surface)
}
