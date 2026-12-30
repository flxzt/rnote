use gtk4::{cairo, gdk, glib, prelude::*};
use rnote_engine::{Engine, pens::PenStyle};
use std::collections::HashMap;

use crate::config;

/// hotspot coordinates for the 64x64 cursor svgs
const CURSOR_HOTSPOT_X: i32 = 32;
const CURSOR_HOTSPOT_Y: i32 = 32;

/// offset in pixels for placing the 16x16 tool indicator onto the 64x64 cursor
const TOOL_INDICATOR_OFFSET_X: f64 = 40.;
const TOOL_INDICATOR_OFFSET_Y: f64 = 40.;

const TOOL_INDICATOR_OPACITY: f64 = 0.8;

#[cfg(target_endian = "little")]
const CAIRO_ARGB32_MEMORY_FORMAT: gdk::MemoryFormat = gdk::MemoryFormat::B8g8r8a8Premultiplied;
#[cfg(target_endian = "big")]
const CAIRO_ARGB32_MEMORY_FORMAT: gdk::MemoryFormat = gdk::MemoryFormat::A8r8g8b8Premultiplied;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

#[derive(Debug)]
pub(crate) struct CanvasCursor {
    pub(crate) regular_cursor_icon_name: String,
    pub(crate) regular_cursor: gdk::Cursor,
    regular_cursor_cache: HashMap<Option<CursorToolIndicator>, gdk::Cursor>,
    pub(crate) drawing_cursor_icon_name: String,
    pub(crate) drawing_cursor: gdk::Cursor,
    pub(crate) invisible_cursor: gdk::Cursor,

    pub(crate) show_tool_indicator: bool,
    pub(crate) tool_indicator: Option<CursorToolIndicator>,
    pub(crate) drawing_cursor_enabled: bool,
    pub(crate) show_drawing_cursor: bool,
}

impl Default for CanvasCursor {
    fn default() -> Self {
        Self::new(None)
    }
}

impl CanvasCursor {
    pub(crate) const DEFAULT_SHOW_TOOL_INDICATOR: bool = false;

    pub(crate) fn new(tool_indicator: Option<CursorToolIndicator>) -> Self {
        let show_tool_indicator = Self::DEFAULT_SHOW_TOOL_INDICATOR;
        let regular_cursor_icon_name = String::from("cursor-dot-medium");
        let effective_tool = show_tool_indicator.then_some(tool_indicator).flatten();
        let regular_cursor = build_cursor(&regular_cursor_icon_name, effective_tool);
        let mut regular_cursor_cache = HashMap::new();
        regular_cursor_cache.insert(effective_tool, regular_cursor.clone());
        let drawing_cursor_icon_name = String::from("cursor-dot-small");
        let drawing_cursor = build_cursor(&drawing_cursor_icon_name, None);
        let invisible_cursor = build_cursor("cursor-invisible", None);
        Self {
            regular_cursor_icon_name,
            regular_cursor,
            regular_cursor_cache,
            drawing_cursor_icon_name,
            drawing_cursor,
            invisible_cursor,
            show_tool_indicator,
            tool_indicator,
            drawing_cursor_enabled: false,
            show_drawing_cursor: false,
        }
    }

    pub(crate) fn active_cursor(&self) -> &gdk::Cursor {
        if self.drawing_cursor_enabled {
            if self.show_drawing_cursor {
                &self.drawing_cursor
            } else {
                &self.invisible_cursor
            }
        } else {
            &self.regular_cursor
        }
    }

    /// returns Some only if cursor has changed and needs to update
    pub(crate) fn set_regular_cursor_icon_name(&mut self, name: String) -> Option<gdk::Cursor> {
        if self.regular_cursor_icon_name == name {
            return None;
        }
        self.regular_cursor_icon_name = name;
        self.regular_cursor_cache.clear();
        self.update_regular_cursor()
    }

    /// returns Some only if cursor has changed and needs to update
    pub(crate) fn set_drawing_cursor_icon_name(&mut self, name: String) -> Option<gdk::Cursor> {
        if self.drawing_cursor_icon_name == name {
            return None;
        }
        self.drawing_cursor_icon_name = name;
        self.drawing_cursor = build_cursor(&self.drawing_cursor_icon_name, None);
        (self.drawing_cursor_enabled && self.show_drawing_cursor)
            .then_some(self.drawing_cursor.clone())
    }

    /// returns Some only if cursor has changed and needs to update
    pub(crate) fn set_tool_indicator(
        &mut self,
        tool: Option<CursorToolIndicator>,
    ) -> Option<gdk::Cursor> {
        if self.tool_indicator == tool {
            return None;
        }
        self.tool_indicator = tool;
        if !self.show_tool_indicator {
            return None;
        }
        self.update_regular_cursor()
    }

    pub(crate) fn set_drawing_enabled(&mut self, enabled: bool) -> Option<gdk::Cursor> {
        if self.drawing_cursor_enabled == enabled {
            return None;
        }
        self.drawing_cursor_enabled = enabled;
        Some(self.active_cursor().clone())
    }

    /// returns Some only if cursor has changed and needs to update
    pub(crate) fn set_show_drawing_cursor(&mut self, show: bool) -> Option<gdk::Cursor> {
        if self.show_drawing_cursor == show {
            return None;
        }
        self.show_drawing_cursor = show;
        self.drawing_cursor_enabled
            .then_some(self.active_cursor().clone())
    }

    /// returns Some only if cursor has changed and needs to update
    pub(crate) fn set_show_tool_indicator(&mut self, show: bool) -> Option<gdk::Cursor> {
        if self.show_tool_indicator == show {
            return None;
        }
        let prev_effective = self.effective_tool_indicator();
        self.show_tool_indicator = show;
        if self.effective_tool_indicator() == prev_effective {
            return None;
        }
        self.update_regular_cursor()
    }

    fn update_regular_cursor(&mut self) -> Option<gdk::Cursor> {
        let tool = self.effective_tool_indicator();
        let cursor = self
            .regular_cursor_cache
            .entry(tool)
            .or_insert_with(|| build_cursor(&self.regular_cursor_icon_name, tool))
            .clone();
        self.regular_cursor = cursor;
        (!self.drawing_cursor_enabled).then_some(self.regular_cursor.clone())
    }

    fn effective_tool_indicator(&self) -> Option<CursorToolIndicator> {
        self.show_tool_indicator
            .then_some(self.tool_indicator)
            .flatten()
    }
}

fn build_cursor(base_cursor_icon_name: &str, tool: Option<CursorToolIndicator>) -> gdk::Cursor {
    let base_texture = gdk::Texture::from_resource(&format!(
        "{}icons/scalable/actions/{}.svg",
        config::APP_IDPATH,
        base_cursor_icon_name
    ));
    if let Some(tool) = tool {
        let tool_indicator = gdk::Texture::from_resource(&format!(
            "{}icons/scalable/actions/{}.svg",
            config::APP_IDPATH,
            tool.icon_name()
        ));

        gdk::Cursor::from_texture(
            &combine_cursor_textures(&base_texture, &tool_indicator),
            CURSOR_HOTSPOT_X,
            CURSOR_HOTSPOT_Y,
            gdk::Cursor::from_name("default", None).as_ref(),
        )
    } else {
        gdk::Cursor::from_texture(
            &base_texture,
            CURSOR_HOTSPOT_X,
            CURSOR_HOTSPOT_Y,
            gdk::Cursor::from_name("default", None).as_ref(),
        )
    }
}

fn combine_cursor_textures(
    base_cursor: &gdk::Texture,
    tool_indicator: &gdk::Texture,
) -> gdk::Texture {
    match overlay_textures(
        base_cursor,
        tool_indicator,
        TOOL_INDICATOR_OFFSET_X,
        TOOL_INDICATOR_OFFSET_Y,
        TOOL_INDICATOR_OPACITY,
    ) {
        Ok(texture) => texture.into(),
        Err(e) => {
            tracing::error!("Failed to composite cursor tool indicator, Err: {e:?}");
            base_cursor.clone()
        }
    }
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
    cr.push_group();

    // light outline
    cr.set_source_rgb(0.945, 0.945, 0.945);
    for (dx, dy) in [
        (-1., -1.),
        (0., -1.),
        (1., -1.),
        (-1., 0.),
        (1., 0.),
        (-1., 1.),
        (0., 1.),
        (1., 1.),
    ] {
        cr.mask_surface(&overlay_surface, offset_x + dx, offset_y + dy)?;
    }

    // dark core
    cr.set_source_rgb(0.247, 0.247, 0.247);
    cr.mask_surface(&overlay_surface, offset_x, offset_y)?;
    cr.pop_group_to_source()?;
    cr.paint_with_alpha(opacity)?;

    cr.restore()?;

    drop(cr);
    target.flush();

    let stride = target.stride() as usize;
    let bytes = {
        let data = target.data()?;
        glib::Bytes::from(&*data)
    };

    let result = gdk::MemoryTexture::new(width, height, CAIRO_ARGB32_MEMORY_FORMAT, &bytes, stride);

    Ok(result)
}

fn texture_to_surface(texture: &gdk::Texture) -> anyhow::Result<cairo::ImageSurface> {
    let width = texture.width();
    let height = texture.height();

    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)?;
    let stride = surface.stride() as usize;

    {
        let mut data = surface.data()?;
        texture.download(&mut data, stride);
    }

    surface.mark_dirty();
    Ok(surface)
}
