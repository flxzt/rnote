// Imports
use super::Content;
use crate::{Camera, Drawable};
use itertools::Itertools;
use kurbo::Shape;
use p2d::bounding_volume::Aabb;
use p2d::glamx::DAffine2;
use p2d::math::Vector2;
use piet::{RenderContext, TextLayout, TextLayoutBuilder};
use rnote_compose::Transformable;
use rnote_compose::ext::{AabbExt, DAffine2Ext, Vector2Ext};
use rnote_compose::shapes::Shapeable;
use rnote_compose::{Color, color};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use tracing::error;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename = "font_style")]
pub enum FontStyle {
    #[serde(rename = "regular")]
    Regular,
    #[serde(rename = "italic")]
    Italic,
}

impl Default for FontStyle {
    fn default() -> Self {
        Self::Regular
    }
}

impl From<piet::FontStyle> for FontStyle {
    fn from(piet_font_style: piet::FontStyle) -> Self {
        match piet_font_style {
            piet::FontStyle::Regular => Self::Regular,
            piet::FontStyle::Italic => Self::Italic,
        }
    }
}

impl From<FontStyle> for piet::FontStyle {
    fn from(font_style: FontStyle) -> Self {
        match font_style {
            FontStyle::Regular => piet::FontStyle::Regular,
            FontStyle::Italic => piet::FontStyle::Italic,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename = "text_style")]
pub enum TextAlignment {
    #[serde(rename = "start")]
    Start,
    #[serde(rename = "center")]
    Center,
    #[serde(rename = "end")]
    End,
    #[serde(rename = "fill")]
    Fill,
}

impl From<piet::TextAlignment> for TextAlignment {
    fn from(value: piet::TextAlignment) -> Self {
        match value {
            piet::TextAlignment::Start => Self::Start,
            piet::TextAlignment::End => Self::End,
            piet::TextAlignment::Center => Self::Center,
            piet::TextAlignment::Justified => Self::Fill,
        }
    }
}

impl From<TextAlignment> for piet::TextAlignment {
    fn from(value: TextAlignment) -> Self {
        match value {
            TextAlignment::Start => piet::TextAlignment::Start,
            TextAlignment::Center => piet::TextAlignment::Center,
            TextAlignment::End => piet::TextAlignment::End,
            TextAlignment::Fill => piet::TextAlignment::Justified,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename = "text_attribute")]
pub enum TextAttribute {
    /// The font family.
    #[serde(rename = "font_family")]
    FontFamily(String),
    /// The font size, in points.
    #[serde(rename = "font_size")]
    FontSize(f64),
    /// The font weight.
    #[serde(rename = "font_weight")]
    FontWeight(u16),
    /// The foreground color of the text.
    #[serde(rename = "text_color")]
    TextColor(Color),
    /// The font style.
    #[serde(rename = "font_style")]
    Style(FontStyle),
    /// Underline.
    #[serde(rename = "underline")]
    Underline(bool),
    /// Strikethrough.
    #[serde(rename = "strikethrough")]
    Strikethrough(bool),
}

impl From<piet::TextAttribute> for TextAttribute {
    fn from(value: piet::TextAttribute) -> Self {
        match value {
            piet::TextAttribute::FontFamily(font_family) => {
                Self::FontFamily(font_family.name().to_string())
            }
            piet::TextAttribute::FontSize(font_size) => Self::FontSize(font_size),
            piet::TextAttribute::Weight(font_weight) => Self::FontWeight(font_weight.to_raw()),
            piet::TextAttribute::TextColor(color) => Self::TextColor(Color::from(color)),
            piet::TextAttribute::Style(font_style) => Self::Style(font_style.into()),
            piet::TextAttribute::Underline(underline) => Self::Underline(underline),
            piet::TextAttribute::Strikethrough(strikethrough) => Self::Strikethrough(strikethrough),
        }
    }
}

impl TextAttribute {
    pub fn try_into_piet<T>(self, piet_text: &mut T) -> anyhow::Result<piet::TextAttribute>
    where
        T: piet::Text,
    {
        match self {
            TextAttribute::FontFamily(font_family) => piet_text
                .font_family(font_family.as_str())
                .map(piet::TextAttribute::FontFamily)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "query piet font family returned None for font family '{font_family}"
                    )
                }),
            TextAttribute::FontSize(font_size) => Ok(piet::TextAttribute::FontSize(font_size)),
            TextAttribute::FontWeight(font_weight) => Ok(piet::TextAttribute::Weight(
                piet::FontWeight::new(font_weight),
            )),
            TextAttribute::TextColor(color) => {
                Ok(piet::TextAttribute::TextColor(piet::Color::from(color)))
            }
            TextAttribute::Style(style) => {
                Ok(piet::TextAttribute::Style(piet::FontStyle::from(style)))
            }
            TextAttribute::Underline(underline) => Ok(piet::TextAttribute::Underline(underline)),
            TextAttribute::Strikethrough(strikethrough) => {
                Ok(piet::TextAttribute::Strikethrough(strikethrough))
            }
        }
    }

    fn same_variant(&self, other: &TextAttribute) -> bool {
        match (self, other) {
            (TextAttribute::FontFamily(_), TextAttribute::FontFamily(_))
            | (TextAttribute::FontSize(_), TextAttribute::FontSize(_))
            | (TextAttribute::FontWeight(_), TextAttribute::FontWeight(_))
            | (TextAttribute::TextColor(_), TextAttribute::TextColor(_))
            | (TextAttribute::Style(_), TextAttribute::Style(_))
            | (TextAttribute::Underline(_), TextAttribute::Underline(_))
            | (TextAttribute::Strikethrough(_), TextAttribute::Strikethrough(_)) => true,
            (_, _) => false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename = "ranged_text_attribute")]
pub struct RangedTextAttribute {
    #[serde(rename = "range")]
    pub range: Range<usize>,
    #[serde(rename = "attribute")]
    pub attribute: TextAttribute,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename = "text_style")]
pub struct TextStyle {
    #[serde(rename = "font_family")]
    pub font_family: String,
    #[serde(rename = "font_size")]
    pub font_size: f64,
    #[serde(rename = "font_weight")]
    pub font_weight: u16,
    #[serde(rename = "font_style")]
    pub font_style: FontStyle,
    #[serde(rename = "color")]
    pub color: Color,
    #[serde(rename = "max_width")]
    max_width: Option<f64>,
    #[serde(rename = "alignment")]
    pub alignment: TextAlignment,

    #[serde(rename = "ranged_text_attributes")]
    pub ranged_text_attributes: Vec<RangedTextAttribute>,
    #[serde(rename = "markdown_enabled", default)]
    pub markdown_enabled: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_family: String::from(Self::FONT_FAMILY_DEFAULT),
            font_size: Self::FONT_SIZE_DEFAULT,
            font_weight: Self::FONT_WEIGHT_DEFAULT,
            font_style: FontStyle::default(),
            color: Self::FONT_COLOR_DEFAULT,
            max_width: None,
            alignment: TextAlignment::Start,
            ranged_text_attributes: vec![],
            markdown_enabled: false,
        }
    }
}

impl TextStyle {
    pub const FONT_FAMILY_DEFAULT: &'static str = "serif";
    pub const FONT_SIZE_DEFAULT: f64 = 32.0;
    pub const FONT_SIZE_MIN: f64 = 1.0;
    pub const FONT_SIZE_MAX: f64 = 512.0;
    pub const FONT_WEIGHT_DEFAULT: u16 = 500;
    pub const FONT_COLOR_DEFAULT: Color = Color::BLACK;

    pub fn max_width(&self) -> Option<f64> {
        self.max_width
    }

    pub fn set_max_width(&mut self, max_width: Option<f64>) {
        self.max_width = max_width.map(|w| w.max(0.));
    }

    pub fn build_text_layout<T>(
        &self,
        piet_text: &mut T,
        text: String,
    ) -> anyhow::Result<T::TextLayout>
    where
        T: piet::Text,
    {
        let font_family = piet_text
            .font_family(&self.font_family)
            .unwrap_or(piet::FontFamily::SERIF);

        let mut text_layout_builder = piet_text
            .new_text_layout(text)
            .font(font_family, self.font_size)
            .alignment(self.alignment.into())
            .default_attribute(piet::TextAttribute::Weight(piet::FontWeight::new(
                self.font_weight,
            )))
            .default_attribute(piet::TextAttribute::Style(self.font_style.into()))
            .text_color(self.color.into());

        if let Some(max_width) = self.max_width {
            text_layout_builder = text_layout_builder.max_width(max_width);
        }

        // We need to sort the ranges before adding them to the text layout, else attributes might be skipped.
        // The cairo backend asserts for it in debug builds.
        //
        // see https://docs.rs/piet/latest/piet/trait.TextLayoutBuilder.html#tymethod.range_attribute
        let mut ranged_text_attributes = self.ranged_text_attributes.clone();
        ranged_text_attributes.sort_unstable_by_key(|first| first.range.start);

        // Apply ranged attributes
        for (range, piet_attr) in ranged_text_attributes
            .into_iter()
            .filter_map(|ranged_attr| {
                Some((
                    ranged_attr.range,
                    ranged_attr.attribute.try_into_piet(piet_text).ok()?,
                ))
            })
        {
            text_layout_builder = text_layout_builder.range_attribute(range, piet_attr);
        }

        text_layout_builder
            .build()
            .map_err(|e| anyhow::anyhow!("Building piet text layout failed, Err: {e:?}"))
    }

    pub fn untransformed_size<T>(&self, piet_text: &mut T, text: String) -> anyhow::Result<Vector2>
    where
        T: piet::Text,
    {
        let text_layout = self.build_text_layout(piet_text, text)?;
        let size = text_layout.size();
        Ok(Vector2::new(size.width, size.height))
    }

    /// The cursors line metric relative to the textstroke bounds.
    pub fn lines<T>(&self, piet_text: &mut T, text: String) -> anyhow::Result<Vec<piet::LineMetric>>
    where
        T: piet::Text,
    {
        let text_layout = self.build_text_layout(piet_text, text)?;

        Ok((0..text_layout.line_count())
            .map(|line| text_layout.line_metric(line).unwrap())
            .collect::<Vec<piet::LineMetric>>())
    }

    /// The cursors line metric relative to the textstroke bounds.
    ///
    /// Index must be at a grapheme boundary.
    pub fn cursor_line_metric<T>(
        &self,
        piet_text: &mut T,
        text: String,
        index: usize,
    ) -> anyhow::Result<piet::LineMetric>
    where
        T: piet::Text,
    {
        let lines = self.lines(piet_text, text)?;
        let cur_line = piet::util::line_number_for_position(&lines, index);

        Ok(lines[cur_line].to_owned())
    }

    pub fn cursor_hittest_position<T>(
        &self,
        piet_text: &mut T,
        text: String,
        cursor: &GraphemeCursor,
    ) -> anyhow::Result<piet::HitTestPosition>
    where
        T: piet::Text,
    {
        let text_layout = self.build_text_layout(piet_text, text)?;

        Ok(text_layout.hit_test_text_position(cursor.cur_cursor()))
    }

    pub fn get_selection_rects_for_cursors(
        &self,
        text: String,
        cursor: &GraphemeCursor,
        selection_cursor: &GraphemeCursor,
    ) -> anyhow::Result<Vec<kurbo::Rect>> {
        let text_layout = self
            .build_text_layout(&mut piet_cairo::CairoText::new(), text)
            .map_err(|e| anyhow::anyhow!("Building text layout failed, Err: {e:?}"))?;

        let range = if selection_cursor.cur_cursor() >= cursor.cur_cursor() {
            cursor.cur_cursor()..selection_cursor.cur_cursor()
        } else {
            selection_cursor.cur_cursor()..cursor.cur_cursor()
        };

        Ok(text_layout.rects_for_range(range))
    }

    /// Draw the cursor.
    pub fn draw_cursor(
        &self,
        cx: &mut impl piet::RenderContext,
        text: String,
        cursor: &GraphemeCursor,
        affine: &DAffine2,
        camera: &Camera,
    ) -> anyhow::Result<()> {
        const CURSOR_COLOR: piet::Color = color::GNOME_DARKS[2];
        const CURSOR_OUTLINE_COLOR: piet::Color = color::GNOME_BRIGHTS[0];
        let text_cursor_width = 2.0 / camera.total_zoom();

        if let Ok(cursor_line_metric) =
            self.cursor_line_metric(cx.text(), text.clone(), cursor.cur_cursor())
        {
            let x_pos = self
                .cursor_hittest_position(cx.text(), text, cursor)?
                .point
                .x;

            let text_cursor = affine.to_kurbo()
                * kurbo::Line::new(
                    kurbo::Point::new(x_pos, cursor_line_metric.y_offset),
                    kurbo::Point::new(
                        x_pos,
                        cursor_line_metric.y_offset + cursor_line_metric.height,
                    ),
                );

            cx.stroke_styled(
                text_cursor,
                &CURSOR_OUTLINE_COLOR,
                text_cursor_width,
                &piet::StrokeStyle::default().line_cap(piet::LineCap::Butt),
            );
            cx.stroke_styled(
                text_cursor,
                &CURSOR_COLOR,
                text_cursor_width * 0.8,
                &piet::StrokeStyle::default().line_cap(piet::LineCap::Butt),
            );
        }

        Ok(())
    }

    pub fn draw_text_selection(
        &self,
        cx: &mut impl piet::RenderContext,
        text: String,
        cursor: &GraphemeCursor,
        selection_cursor: &GraphemeCursor,
        affine: &DAffine2,
        camera: &Camera,
    ) {
        const OUTLINE_COLOR: piet::Color = color::GNOME_BLUES[2];
        const FILL_COLOR: piet::Color = color::GNOME_BLUES[1].with_a8(25);
        let outline_width = 1.5 / camera.total_zoom();

        if let Ok(selection_rects) =
            self.get_selection_rects_for_cursors(text, cursor, selection_cursor)
        {
            for selection_rect in selection_rects {
                let outline = affine.to_kurbo() * selection_rect.to_path(0.5);

                cx.fill(&outline, &FILL_COLOR);
                cx.stroke(&outline, &OUTLINE_COLOR, outline_width);
            }
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct MarkdownSizeCache(std::sync::RwLock<Option<(u64, Vector2)>>);

impl Clone for MarkdownSizeCache {
    fn clone(&self) -> Self {
        let guard = self.0.read().unwrap_or_else(|e| e.into_inner());
        Self(std::sync::RwLock::new(*guard))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename = "textstroke")]
pub struct TextStroke {
    #[serde(rename = "text")]
    pub text: String,
    /// The affine transformation of the text stroke.
    ///
    /// The translation part is the position of the upper left corner
    #[serde(
        rename = "affine",
        alias = "transform",
        with = "rnote_compose::serialize::glam_daffine2_f64_dp3"
    )]
    pub affine: DAffine2,
    #[serde(rename = "text_style")]
    pub text_style: TextStyle,
    /// True while the typewriter is actively editing this stroke (shows raw Markdown/LaTeX source).
    #[serde(skip)]
    pub editing: bool,
    /// Cached `measure_markdown` size keyed by a hash of `(text, text_style)`.
    #[serde(skip)]
    pub(crate) markdown_size_cache: MarkdownSizeCache,
}

impl Default for TextStroke {
    fn default() -> Self {
        Self {
            text: String::default(),
            affine: DAffine2::IDENTITY,
            text_style: TextStyle::default(),
            editing: false,
            markdown_size_cache: MarkdownSizeCache::default(),
        }
    }
}

impl Transformable for TextStroke {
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

impl Shapeable for TextStroke {
    fn bounds(&self) -> Aabb {
        let untransformed_size = if self.should_render_markdown() {
            let key = self.markdown_cache_key();
            if let Ok(guard) = self.markdown_size_cache.0.read()
                && let Some((cached_key, cached_size)) = *guard
                && cached_key == key
            {
                cached_size
            } else {
                let measured = super::markdown::measure_markdown(
                    &mut piet_cairo::CairoText::new(),
                    &self.text,
                    &self.text_style,
                )
                .maxs(&Vector2::splat(1.));
                if let Ok(mut guard) = self.markdown_size_cache.0.write() {
                    *guard = Some((key, measured));
                }
                measured
            }
        } else {
            self.text_style
                .untransformed_size(&mut piet_cairo::CairoText::new(), self.text.clone())
                .unwrap_or(Vector2::splat(self.text_style.font_size))
                .maxs(&Vector2::splat(1.))
        };

        self.affine
            .transform_aabb(Aabb::new(Vector2::ZERO, untransformed_size))
    }

    fn hitboxes(&self) -> Vec<Aabb> {
        if self.should_render_markdown() {
            return vec![self.bounds()];
        }

        let text_layout = match self
            .text_style
            .build_text_layout(&mut piet_cairo::CairoText::new(), self.text.clone())
        {
            Ok(text_layout) => text_layout,
            Err(e) => {
                error!("Building text layout failed while calculating the hitboxes, Err: {e:?}");
                return vec![self.bounds()];
            }
        };

        let mut hitboxes: Vec<Aabb> = text_layout
            .rects_for_range(0..self.text.len())
            .into_iter()
            .map(|rect| self.affine.transform_aabb(Aabb::from_kurbo_rect(rect)))
            .collect();

        let text_size = text_layout.size();

        if hitboxes.is_empty() {
            hitboxes.push(self.affine.transform_aabb(Aabb::new_positive(
                Vector2::ZERO,
                Vector2::new(text_size.width, text_size.height).maxs(&Vector2::splat(1.)),
            )))
        }

        hitboxes
    }

    fn outline_path(&self) -> kurbo::BezPath {
        self.bounds().to_kurbo_rect().to_path(0.25)
    }
}

impl Content for TextStroke {
    fn update_geometry(&mut self) {}
}

impl Drawable for TextStroke {
    fn draw(&self, cx: &mut impl RenderContext, _image_scale: f64) -> anyhow::Result<()> {
        cx.save().map_err(|e| anyhow::anyhow!("{e:?}"))?;

        if self.should_render_markdown() {
            cx.transform(self.affine.to_kurbo());
            super::markdown::draw_markdown(cx, &self.text, &self.text_style)?;
        } else if let Ok(text_layout) = self
            .text_style
            .build_text_layout(cx.text(), self.text.clone())
        {
            cx.transform(self.affine.to_kurbo());
            cx.draw_text(&text_layout, kurbo::Point::ZERO)
        }

        cx.restore().map_err(|e| anyhow::anyhow!("{e:?}"))?;
        Ok(())
    }
}

impl TextStroke {
    pub fn new(text: String, upper_left_pos: Vector2, text_style: TextStyle) -> Self {
        Self {
            text,
            affine: DAffine2::from_translation(upper_left_pos),
            text_style,
            editing: false,
            markdown_size_cache: MarkdownSizeCache::default(),
        }
    }

    fn markdown_cache_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.text.hash(&mut hasher);
        self.text_style.font_size.to_bits().hash(&mut hasher);
        self.text_style
            .max_width()
            .map(f64::to_bits)
            .hash(&mut hasher);
        self.text_style.font_family.hash(&mut hasher);
        self.text_style.font_weight.hash(&mut hasher);
        (self.text_style.font_style as u8).hash(&mut hasher);
        match self.text_style.alignment {
            TextAlignment::Start => 0u8,
            TextAlignment::Center => 1u8,
            TextAlignment::End => 2u8,
            TextAlignment::Fill => 3u8,
        }
        .hash(&mut hasher);
        hasher.finish()
    }

    pub fn should_render_markdown(&self) -> bool {
        self.text_style.markdown_enabled && !self.editing && !self.text.is_empty()
    }

    pub fn get_text_slice_for_range(&self, range: Range<usize>) -> &str {
        &self.text[range]
    }

    /// Get a cursor matching best for the given coordinate.
    ///
    /// `coord` must be in global coordinate space.
    pub fn get_cursor_for_global_coord(&self, coord: Vector2) -> anyhow::Result<GraphemeCursor> {
        let text_layout = self
            .text_style
            .build_text_layout(&mut piet_cairo::CairoText::new(), self.text.clone())
            .map_err(|e| anyhow::anyhow!("Building text layout failed, Err: {e:?}"))?;
        let hit_test_point = text_layout.hit_test_point(
            self.affine
                .inverse()
                .transform_point2(coord)
                .to_kurbo_point(),
        );

        Ok(GraphemeCursor::new(
            hit_test_point.idx,
            self.text.len(),
            true,
        ))
    }

    pub fn insert_text_after_cursor(&mut self, text: &str, cursor: &mut GraphemeCursor) {
        self.text.insert_str(cursor.cur_cursor(), text);

        // translate the text attributes
        self.translate_attrs_after_cursor(cursor.cur_cursor(), text.len() as i32);

        *cursor = GraphemeCursor::new(cursor.cur_cursor() + text.len(), self.text.len(), true);
    }

    pub fn remove_grapheme_before_cursor(&mut self, cursor: &mut GraphemeCursor) {
        if !self.text.is_empty() && self.text.len() >= cursor.cur_cursor() {
            let cur_pos = cursor.cur_cursor();

            if let Some(prev_pos) = cursor.prev_boundary(&self.text, 0).unwrap() {
                self.remove_attrs_for_range(prev_pos..cur_pos);
                self.text.replace_range(prev_pos..cur_pos, "");

                // translate the text attributes
                self.translate_attrs_after_cursor(
                    prev_pos,
                    prev_pos as i32 - cur_pos as i32 + "".len() as i32,
                );
            }

            // New text length, new cursor
            *cursor = GraphemeCursor::new(cursor.cur_cursor(), self.text.len(), true);
        }
    }

    pub fn remove_grapheme_after_cursor(&mut self, cursor: &mut GraphemeCursor) {
        if !self.text.is_empty() && self.text.len() > cursor.cur_cursor() {
            let cur_pos = cursor.cur_cursor();

            if let Some(next_pos) = cursor.clone().next_boundary(&self.text, 0).unwrap() {
                self.remove_attrs_for_range(cur_pos..next_pos);
                self.text.replace_range(cur_pos..next_pos, "");

                // translate the text attributes
                self.translate_attrs_after_cursor(
                    cur_pos,
                    -(next_pos as i32 - cur_pos as i32) + "".len() as i32,
                );
            }

            // New text length, new cursor
            *cursor = GraphemeCursor::new(cur_pos, self.text.len(), true);
        }
    }

    pub fn remove_word_before_cursor(&mut self, cursor: &mut GraphemeCursor) {
        let cur_pos = cursor.cur_cursor();
        let prev_pos = self.get_prev_word_start_index(cur_pos);

        if cur_pos != prev_pos {
            self.remove_attrs_for_range(prev_pos..cur_pos);
            self.text.replace_range(prev_pos..cur_pos, "");

            // translate the text attributes
            self.translate_attrs_after_cursor(
                prev_pos,
                prev_pos as i32 - cur_pos as i32 + "".len() as i32,
            );

            // New text length, new cursor
            *cursor = GraphemeCursor::new(prev_pos, self.text.len(), true);
        }
    }

    pub fn remove_word_after_cursor(&mut self, cursor: &mut GraphemeCursor) {
        let cur_pos = cursor.cur_cursor();
        let next_pos = self.get_next_word_end_index(cur_pos);

        if cur_pos != next_pos {
            self.remove_attrs_for_range(cur_pos..next_pos);
            self.text.replace_range(cur_pos..next_pos, "");

            // translate the text attributes
            self.translate_attrs_after_cursor(
                cur_pos,
                -(next_pos as i32 - cur_pos as i32) + "".len() as i32,
            );

            // New text length, new cursor
            *cursor = GraphemeCursor::new(cur_pos, self.text.len(), true);
        }
    }

    pub fn replace_text_between_selection_cursors(
        &mut self,
        cursor: &mut GraphemeCursor,
        selection_cursor: &mut GraphemeCursor,
        replace_text: &str,
    ) {
        let cursor_pos = cursor.cur_cursor();
        let selection_cursor_pos = selection_cursor.cur_cursor();

        let cursor_range = if cursor_pos < selection_cursor_pos {
            cursor_pos..selection_cursor_pos
        } else {
            selection_cursor_pos..cursor_pos
        };

        self.text.replace_range(cursor_range.clone(), replace_text);

        let delta = replace_text.len() as i32 - (cursor_range.end - cursor_range.start) as i32;
        if cursor_range.start < cursor_range.end {
            self.remove_attrs_for_range(cursor_range.clone());
        }
        self.translate_attrs_after_cursor(cursor_range.start, delta);

        *cursor = GraphemeCursor::new(
            cursor_range.start + replace_text.len(),
            self.text.len(),
            true,
        );
        *selection_cursor = GraphemeCursor::new(
            cursor_range.start + replace_text.len(),
            self.text.len(),
            true,
        );
    }

    /// Translate the ranged text attributes after the given cursor.
    ///
    /// Overlapping ranges are extended / shrunk
    fn translate_attrs_after_cursor(&mut self, from_pos: usize, offset: i32) {
        for attr in self.text_style.ranged_text_attributes.iter_mut() {
            if attr.range.start > from_pos {
                if offset >= 0 {
                    attr.range.start = attr
                        .range
                        .start
                        .saturating_add(offset.unsigned_abs() as usize);
                    attr.range.end = attr
                        .range
                        .end
                        .saturating_add(offset.unsigned_abs() as usize);
                } else {
                    let delta = offset.unsigned_abs() as usize;
                    attr.range.start = attr.range.start.saturating_sub(delta).max(from_pos);
                    attr.range.end = attr.range.end.saturating_sub(delta).max(from_pos);
                }
            } else if attr.range.end > from_pos {
                if offset >= 0 {
                    attr.range.end = attr
                        .range
                        .end
                        .saturating_add(offset.unsigned_abs() as usize);
                } else {
                    let delta = offset.unsigned_abs() as usize;
                    attr.range.end = attr.range.end.saturating_sub(delta).max(from_pos);
                }
            }
        }
    }

    /// Remove all attributes in the given range.
    pub fn remove_attrs_for_range(&mut self, range: Range<usize>) {
        // partition into attrs that intersect the range, and those who don't and will be retained
        let (intersecting_attrs, mut retained_attrs) = get_intersecting_attrs_for_range(
            &range,
            self.text_style.ranged_text_attributes.clone(),
        );

        // Truncate and filter the ranges of intersecting attrs
        let truncated_attrs = remove_intersecting_attrs_in_range(&range, intersecting_attrs);

        // Set the updated attributes
        self.text_style.ranged_text_attributes = {
            retained_attrs.extend(truncated_attrs);
            retained_attrs
        };
    }

    /// Replace the attribute of the same type in the given range.
    pub fn replace_attr_for_range(&mut self, range: Range<usize>, text_attribute: TextAttribute) {
        let (intersecting_attrs, mut retained_attrs) = get_intersecting_attrs_for_range(
            &range,
            self.text_style.ranged_text_attributes.clone(),
        );
        let truncated_attrs = remove_intersecting_attrs_in_range(
            &range,
            intersecting_attrs
                .into_iter()
                .filter(|attr| attr.attribute.same_variant(&text_attribute))
                .collect(),
        );
        self.text_style.ranged_text_attributes = {
            retained_attrs.extend(truncated_attrs);
            retained_attrs.push(RangedTextAttribute {
                range,
                attribute: text_attribute,
            });
            retained_attrs
        };
    }

    pub fn toggle_attrs_for_range(&mut self, range: Range<usize>, text_attribute: TextAttribute) {
        let (matching_attributes, mut non_matching_attrs) = self
            .text_style
            .ranged_text_attributes
            .clone()
            .into_iter()
            .partition(|attr| attr.attribute.same_variant(&text_attribute));

        let (intersecting_attrs, retained_attrs) =
            get_intersecting_attrs_for_range(&range, matching_attributes);

        let toggled_attribute = intersecting_attrs
            .clone()
            .into_iter()
            .sorted_by(|a, b| (a.range.end - a.range.start).cmp(&(b.range.end - b.range.start)))
            // Filter out any that became empty or are contained in the given range
            .collect::<Vec<RangedTextAttribute>>()
            .first()
            .map(|attr| match &attr.attribute {
                TextAttribute::Strikethrough(strike) => Some(TextAttribute::Strikethrough(!strike)),
                TextAttribute::Underline(underline) => Some(TextAttribute::Underline(!underline)),
                TextAttribute::Style(FontStyle::Regular) => {
                    Some(TextAttribute::Style(FontStyle::Italic))
                }
                TextAttribute::Style(FontStyle::Italic) => {
                    Some(TextAttribute::Style(FontStyle::Regular))
                }
                TextAttribute::FontWeight(_bold_weight) => None,
                _ => Some(text_attribute.clone()),
            })
            .unwrap_or_else(|| Some(text_attribute.clone()));

        let truncated_attrs = remove_intersecting_attrs_in_range(&range, intersecting_attrs);

        non_matching_attrs.extend(retained_attrs);
        non_matching_attrs.extend(truncated_attrs);
        if let Some(attribute) = toggled_attribute {
            non_matching_attrs.push(RangedTextAttribute { attribute, range });
        }

        self.text_style.ranged_text_attributes = non_matching_attrs;
    }

    pub fn update_selection_entire_text(
        &self,
        cursor: &mut GraphemeCursor,
        selection_cursor: &mut GraphemeCursor,
    ) {
        cursor.set_cursor(self.text.len());
        selection_cursor.set_cursor(0);
    }

    fn get_prev_word_start_index(&self, current_char_index: usize) -> usize {
        for (start_index, _) in self.text.unicode_word_indices().rev() {
            if start_index < current_char_index {
                return start_index;
            }
        }

        current_char_index
    }

    fn get_prev_word_boundary_index(&self, current_char_index: usize) -> usize {
        for (start_index, word) in self.text.unicode_word_indices().rev() {
            let end_index = start_index + word.len();

            if end_index < current_char_index {
                return end_index;
            }

            if start_index < current_char_index {
                return start_index;
            }
        }

        current_char_index
    }

    fn get_next_word_end_index(&self, current_char_index: usize) -> usize {
        for (start_index, word) in self.text.unicode_word_indices() {
            let end_index = start_index + word.len();

            if end_index > current_char_index {
                return end_index;
            }
        }

        current_char_index
    }

    fn get_next_word_boundary_index(&self, current_char_index: usize) -> usize {
        for (start_index, word) in self.text.unicode_word_indices() {
            if start_index >= current_char_index {
                return start_index;
            }

            let end_index = start_index + word.len();

            if end_index >= current_char_index {
                return end_index;
            }
        }

        current_char_index
    }

    pub fn move_cursor_back(&self, cursor: &mut GraphemeCursor) {
        // Can't fail, we are providing the entire text
        cursor.prev_boundary(&self.text, 0).unwrap();
    }

    pub fn move_cursor_forward(&self, cursor: &mut GraphemeCursor) {
        // Can't fail, we are providing the entire text
        cursor.next_boundary(&self.text, 0).unwrap();
    }

    pub fn move_cursor_word_back(&self, cursor: &mut GraphemeCursor) {
        cursor.set_cursor(self.get_prev_word_start_index(cursor.cur_cursor()));
    }

    pub fn move_cursor_word_boundary_back(&self, cursor: &mut GraphemeCursor) {
        cursor.set_cursor(self.get_prev_word_boundary_index(cursor.cur_cursor()));
    }

    pub fn move_cursor_word_forward(&self, cursor: &mut GraphemeCursor) {
        cursor.set_cursor(self.get_next_word_end_index(cursor.cur_cursor()));
    }

    pub fn move_cursor_word_boundary_forward(&self, cursor: &mut GraphemeCursor) {
        cursor.set_cursor(self.get_next_word_boundary_index(cursor.cur_cursor()));
    }

    pub fn move_cursor_text_start(&self, cursor: &mut GraphemeCursor) {
        cursor.set_cursor(0);
    }

    pub fn move_cursor_text_end(&self, cursor: &mut GraphemeCursor) {
        cursor.set_cursor(self.text.len());
    }

    pub fn move_cursor_line_start(&self, cursor: &mut GraphemeCursor) {
        if let Ok(lines) = self
            .text_style
            .lines(&mut piet_cairo::CairoText::new(), self.text.clone())
            && let Ok(hittest_position) = self.text_style.cursor_hittest_position(
                &mut piet_cairo::CairoText::new(),
                self.text.clone(),
                cursor,
            )
            && let Some(line_metric) = lines.get(hittest_position.line)
        {
            cursor.set_cursor(line_metric.start_offset);
        }
    }

    pub fn move_cursor_line_end(&self, cursor: &mut GraphemeCursor) {
        if let Ok(lines) = self
            .text_style
            .lines(&mut piet_cairo::CairoText::new(), self.text.clone())
            && let Ok(hittest_position) = self.text_style.cursor_hittest_position(
                &mut piet_cairo::CairoText::new(),
                self.text.clone(),
                cursor,
            )
            && let Some(line_metric) = lines.get(hittest_position.line)
        {
            let mut offset = line_metric.end_offset;

            // `end_offset` is a byte offset into `self.text`; check raw bytes so UTF-8 text is safe.
            if offset > line_metric.start_offset
                && self.text.as_bytes().get(offset - 1) == Some(&b'\n')
            {
                offset -= 1;
            }

            if offset > line_metric.start_offset
                && self.text.as_bytes().get(offset - 1) == Some(&b'\r')
            {
                offset -= 1;
            }

            cursor.set_cursor(offset);
        }
    }

    pub fn move_cursor_line_down(&self, cursor: &mut GraphemeCursor) {
        if let Ok(text_layout) = self
            .text_style
            .build_text_layout(&mut piet_cairo::CairoText::new(), self.text.clone())
            && let Ok(lines) = self
                .text_style
                .lines(&mut piet_cairo::CairoText::new(), self.text.clone())
            && let Ok(hittest_position) = self.text_style.cursor_hittest_position(
                &mut piet_cairo::CairoText::new(),
                self.text.clone(),
                cursor,
            )
        {
            let next_line = (hittest_position.line + 1).min(lines.len().saturating_sub(1));

            if next_line != hittest_position.line {
                // offset the cursor in the next line based on the hit of the x offset of the current cursor,
                // it matches intuition best when fonts are not monospace.
                let hit_test_point = text_layout.hit_test_point(kurbo::Point::new(
                    hittest_position.point.x,
                    lines[next_line].y_offset + lines[next_line].height * 0.5,
                ));

                cursor.set_cursor(hit_test_point.idx);
            }
        }
    }

    pub fn move_cursor_line_up(&self, cursor: &mut GraphemeCursor) {
        if let Ok(text_layout) = self
            .text_style
            .build_text_layout(&mut piet_cairo::CairoText::new(), self.text.clone())
            && let Ok(lines) = self
                .text_style
                .lines(&mut piet_cairo::CairoText::new(), self.text.clone())
            && let Ok(hittest_position) = self.text_style.cursor_hittest_position(
                &mut piet_cairo::CairoText::new(),
                self.text.clone(),
                cursor,
            )
        {
            let prev_line = hittest_position.line.saturating_sub(1);

            if prev_line != hittest_position.line {
                let hit_test_point = text_layout.hit_test_point(kurbo::Point::new(
                    hittest_position.point.x,
                    lines[prev_line].y_offset + lines[prev_line].height * 0.5,
                ));

                cursor.set_cursor(hit_test_point.idx);
            }
        }
    }
}

fn get_intersecting_attrs_for_range(
    range: &Range<usize>,
    ranged_text_attributes: Vec<RangedTextAttribute>,
) -> (Vec<RangedTextAttribute>, Vec<RangedTextAttribute>) {
    ranged_text_attributes
        .into_iter()
        .partition(|attr| attr.range.end > range.start && attr.range.start < range.end)
}

fn remove_intersecting_attrs_in_range(
    range: &Range<usize>,
    intersecting_attrs: Vec<RangedTextAttribute>,
) -> Vec<RangedTextAttribute> {
    intersecting_attrs
        .into_iter()
        .flat_map(|mut attr| {
            if attr.range.start <= range.start && attr.range.end >= range.end {
                // if the attribute completely contains the given range, split it
                let mut first_split_attr = attr.clone();
                first_split_attr.range.end = range.start;
                let mut second_split_attr = attr;
                second_split_attr.range.start = range.end;

                vec![first_split_attr, second_split_attr]
            } else if attr.range.start <= range.start && attr.range.end > range.start {
                // overlapping from the left, so truncate the end
                attr.range.end = range.start;
                vec![attr]
            } else if attr.range.end >= range.end && attr.range.start < range.end {
                // overlapping from the right, so truncate the start
                attr.range.start = range.end;
                vec![attr]
            } else {
                // Else the attribute is in the range, so we discard it
                vec![]
            }
        })
        // Filter out any that became empty or are contained in the given range
        .filter(|attr| !attr.range.is_empty())
        .collect::<Vec<RangedTextAttribute>>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_text_translates_attrs_and_removes_replaced_range() {
        let mut style = TextStyle::default();
        style.ranged_text_attributes = vec![
            RangedTextAttribute {
                range: 2..5,
                attribute: TextAttribute::FontWeight(700),
            },
            RangedTextAttribute {
                range: 7..10,
                attribute: TextAttribute::Underline(true),
            },
        ];
        let mut stroke = TextStroke::new("0123456789".to_string(), Vector2::ZERO, style);
        let mut cursor = GraphemeCursor::new(2, stroke.text.len(), true);
        let mut selection = GraphemeCursor::new(5, stroke.text.len(), true);

        stroke.replace_text_between_selection_cursors(&mut cursor, &mut selection, "A");
        assert_eq!(stroke.text, "01A56789");
        assert_eq!(stroke.text_style.ranged_text_attributes.len(), 1);
        assert_eq!(stroke.text_style.ranged_text_attributes[0].range, 5..8);
    }

    #[test]
    fn move_cursor_line_end_handles_multibyte_utf8() {
        let stroke = TextStroke::new(
            "äöüß\nsecond".to_string(),
            Vector2::ZERO,
            TextStyle::default(),
        );
        let mut cursor = GraphemeCursor::new(0, stroke.text.len(), true);
        stroke.move_cursor_line_end(&mut cursor);
        // Byte offset of "äöüß" is 8 (before "\n")
        assert_eq!(cursor.cur_cursor(), "äöüß".len());
    }
}
