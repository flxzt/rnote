// Imports
use super::Content;
use crate::{Camera, Drawable};
use itertools::Itertools;
use kurbo::Shape;
use p2d::bounding_volume::Aabb;
use p2d::glamx::DAffine2;
use p2d::math::Vector2;
use parley::{FontContext, LayoutContext, PositionedLayoutItem, StyleProperty};
use rnote_compose::Transformable;
use rnote_compose::ext::{AabbExt, DAffine2Ext, Vector2Ext};
use rnote_compose::shapes::Shapeable;
use rnote_compose::utils::convert_pixmap_rgba_to_cairo_argb;
use rnote_compose::{Color, color};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::sync::{LazyLock, RwLock};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};
use vello_cpu::RenderContext;

static FONT_CX: LazyLock<RwLock<FontContext>> = LazyLock::new(|| RwLock::new(FontContext::new()));
static LAYOUT_CX: LazyLock<RwLock<LayoutContext<Color>>> =
    LazyLock::new(|| RwLock::new(LayoutContext::new()));

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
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

impl From<FontStyle> for parley::FontStyle {
    fn from(font_style: FontStyle) -> Self {
        match font_style {
            FontStyle::Regular => parley::FontStyle::Normal,
            FontStyle::Italic => parley::FontStyle::Italic,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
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

impl From<TextAlignment> for parley::Alignment {
    fn from(value: TextAlignment) -> Self {
        match value {
            TextAlignment::Start => parley::Alignment::Start,
            TextAlignment::Center => parley::Alignment::Center,
            TextAlignment::End => parley::Alignment::End,
            TextAlignment::Fill => parley::Alignment::Justify,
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

impl<'a> From<TextAttribute> for StyleProperty<'a, Color> {
    fn from(value: TextAttribute) -> Self {
        match value {
            TextAttribute::FontFamily(family) => StyleProperty::FontFamily(
                parley::FontFamily::Single(parley::FontFamilyName::Named(family.into())),
            ),
            TextAttribute::FontSize(size) => StyleProperty::FontSize(size as f32),
            TextAttribute::FontWeight(weight) => {
                StyleProperty::FontWeight(parley::FontWeight::new(weight as f32))
            }
            TextAttribute::TextColor(color) => StyleProperty::Brush(color),
            TextAttribute::Style(font_style) => StyleProperty::FontStyle(font_style.into()),
            TextAttribute::Underline(v) => StyleProperty::Underline(v),
            TextAttribute::Strikethrough(v) => StyleProperty::Strikethrough(v),
        }
    }
}

impl TextAttribute {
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
    #[serde(rename = "alignment")]
    pub alignment: TextAlignment,
    #[serde(rename = "max_width")]
    max_width: Option<f64>,

    #[serde(rename = "ranged_text_attributes")]
    pub ranged_text_attributes: Vec<RangedTextAttribute>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_family: String::from(Self::FONT_FAMILY_DEFAULT),
            font_size: Self::FONT_SIZE_DEFAULT,
            font_weight: Self::FONT_WEIGHT_DEFAULT,
            font_style: FontStyle::default(),
            color: Self::FONT_COLOR_DEFAULT,
            alignment: TextAlignment::Start,
            max_width: None,
            ranged_text_attributes: vec![],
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename = "textstroke")]
pub struct TextStroke {
    #[serde(rename = "text")]
    text: String,
    /// The affine transformation of the text stroke.
    ///
    /// The translation part is the position of the upper left corner
    #[serde(
        rename = "affine",
        alias = "transform",
        with = "rnote_compose::serialize::glam_daffine2_f64_dp3"
    )]
    affine: DAffine2,
    #[serde(rename = "text_style")]
    pub text_style: TextStyle,
}

impl Default for TextStroke {
    fn default() -> Self {
        Self {
            text: String::default(),
            affine: DAffine2::IDENTITY,
            text_style: TextStyle::default(),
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
        let layout = self.build_text_layout();
        let size = Vector2::new(
            (layout.full_width() as f64).max(self.text_style.max_width().unwrap_or(0.)),
            layout.height() as f64,
        )
        .maxs(&Vector2::splat(1.));
        self.affine.transform_aabb(Aabb::new(Vector2::ZERO, size))
    }

    fn hitboxes(&self) -> Vec<Aabb> {
        let layout = self.build_text_layout();
        let selection = parley::Selection::new(
            parley::Cursor::from_byte_index(&layout, 0, parley::Affinity::Downstream),
            parley::Cursor::from_byte_index(&layout, self.text.len(), parley::Affinity::Upstream),
        );
        selection
            .geometry(&layout)
            .into_iter()
            .map(|(b, _)| {
                self.affine.transform_aabb(Aabb::new(
                    Vector2::new(b.x0, b.y0),
                    Vector2::new(b.x1, b.y1),
                ))
            })
            .collect()
    }

    fn outline_path(&self) -> kurbo::BezPath {
        self.bounds().to_kurbo_rect().into_path(0.1)
    }
}

impl Content for TextStroke {
    fn update_geometry(&mut self) {}
}

impl Drawable for TextStroke {
    fn pos(&self) -> Vector2 {
        self.bounds().mins
    }

    fn extents(&self) -> Vector2 {
        self.bounds().extents()
    }

    fn draw(&self, cx: &mut RenderContext, _image_scale: f64) -> anyhow::Result<()> {
        let state = cx.save_current_state();
        let mut resources = vello_cpu::Resources::new();
        let layout = self.build_text_layout();
        cx.set_transform(*cx.transform() * self.affine.to_kurbo());

        for line in layout.lines() {
            for item in line.items() {
                match item {
                    PositionedLayoutItem::GlyphRun(glyph_run) => {
                        let run = glyph_run.run();
                        let style = glyph_run.style();
                        let normalized_coords = run
                            .normalized_coords()
                            .iter()
                            .map(|c| c.to_bits())
                            .collect::<Vec<i16>>();

                        cx.set_paint(style.brush);
                        cx.glyph_run(&mut resources, run.font())
                            .font_size(run.font_size())
                            .hint(true)
                            .normalized_coords(&normalized_coords)
                            .fill_glyphs(glyph_run.positioned_glyphs().map(|glyph| {
                                vello_cpu::Glyph {
                                    id: glyph.id,
                                    x: glyph.x,
                                    y: glyph.y,
                                }
                            }));
                        if let Some(decoration) = &style.underline {
                            let offset = decoration
                                .offset
                                .unwrap_or(run.font_metrics().underline_offset);
                            let size = decoration.size.unwrap_or(run.font_metrics().underline_size);
                            draw_decoration(cx, decoration.brush, &glyph_run, offset, size);
                        }
                        if let Some(decoration) = &style.strikethrough {
                            let offset = decoration
                                .offset
                                .unwrap_or(run.font_metrics().strikethrough_offset);
                            let size = decoration
                                .size
                                .unwrap_or(run.font_metrics().strikethrough_size);
                            draw_decoration(cx, decoration.brush, &glyph_run, offset, size);
                        }
                    }
                    PositionedLayoutItem::InlineBox(inline_box) => {
                        let (x0, y0) = (inline_box.x as f64, inline_box.y as f64);
                        let (x1, y1) =
                            (x0 + inline_box.width as f64, y0 + inline_box.height as f64);
                        cx.set_paint(self.text_style.color);
                        cx.fill_rect(&kurbo::Rect::new(x0, y0, x1, y1));
                    }
                }
            }
        }

        cx.restore_state(state);
        Ok(())
    }

    fn draw_to_cairo(&self, cx: &cairo::Context, image_scale: f64) -> anyhow::Result<()> {
        // TODO: retain rich text instead of rasterizing the entire text.
        let pos = <Self as Drawable>::pos(self);
        let extents = self.extents();
        let width = extents.x.ceil() as u16;
        let height = extents.y.ceil() as u16;
        let mut vello_target = vello_cpu::Pixmap::new(width, height);
        let mut vello_resources = vello_cpu::Resources::new();
        let mut vello_cx = RenderContext::new(width, height);
        vello_cx.set_transform(DAffine2::from_translation(-pos).to_kurbo());
        self.draw(&mut vello_cx, image_scale)?;
        vello_cx.flush();
        vello_cx.render(&mut vello_target, &mut vello_resources);
        let data = convert_pixmap_rgba_to_cairo_argb(vello_target.data_as_u8_slice().to_vec());

        let mut cairo_surface = cairo::ImageSurface::create_for_data(
            data,
            cairo::Format::ARgb32,
            width as i32,
            height as i32,
            4 * width as i32,
        )?;
        cx.set_source_surface(&mut cairo_surface, pos.x, pos.y)?;
        cx.paint()?;
        Ok(())
    }
}

impl TextStroke {
    pub const CURSOR_COLOR: Color = color::GNOME_DARKS[2];
    pub const CURSOR_OUTLINE_COLOR: Color = color::GNOME_BRIGHTS[0];
    pub const CURSOR_WIDTH: f64 = 3.0;

    pub fn new(text: String, pos: Vector2, text_style: TextStyle) -> Self {
        Self {
            text,
            affine: DAffine2::from_translation(pos),
            text_style,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn build_text_layout(&self) -> parley::Layout<Color> {
        let mut layout_cx = LAYOUT_CX.write().expect("Lock poisoning is unrecoverable");
        let mut font_cx = FONT_CX.write().expect("Lock poisoning is unrecoverable");

        let mut builder = layout_cx.ranged_builder(&mut font_cx, &self.text, 1., true);
        builder.push_default(StyleProperty::Brush(self.text_style.color));
        builder.push_default(StyleProperty::FontFamily(parley::FontFamily::Single(
            parley::FontFamilyName::Named(self.text_style.font_family.clone().into()),
        )));
        builder.push_default(StyleProperty::FontSize(self.text_style.font_size as f32));
        builder.push_default(StyleProperty::FontWeight(parley::FontWeight::new(
            self.text_style.font_weight as f32,
        )));
        builder.push_default(StyleProperty::FontStyle(self.text_style.font_style.into()));

        // We need to sort the ranges before adding them to the text layout, else attributes might be skipped.
        let mut ranged_text_attributes = self.text_style.ranged_text_attributes.clone();
        ranged_text_attributes.sort_unstable_by_key(|first| first.range.start);

        // Apply ranged attributes
        for attr in ranged_text_attributes {
            builder.push(attr.attribute, attr.range);
        }

        let mut layout = builder.build(&self.text);
        layout.break_all_lines(self.text_style.max_width.map(|v| v as f32));
        layout.align(
            self.text_style.alignment.into(),
            parley::AlignmentOptions::default(),
        );
        layout
    }

    /// Draw the cursor.
    pub fn draw_cursor(
        &self,
        cx: &mut RenderContext,
        cursor: &GraphemeCursor,
        camera: &Camera,
    ) -> anyhow::Result<()> {
        let width = Self::CURSOR_WIDTH / camera.total_zoom();
        let inset = -width * 0.8;
        let layout = self.build_text_layout();
        let (cursor_outer, cursor_inner) = {
            let bbox = parley::Cursor::from_byte_index(
                &layout,
                cursor.cur_cursor(),
                parley::Affinity::Downstream,
            )
            .geometry(&layout, width as f32);
            let rect = kurbo::Rect::from_points(
                kurbo::Point::new(bbox.x0, bbox.y0),
                kurbo::Point::new(bbox.x1, bbox.y1),
            );
            let outer = self.affine.to_kurbo() * rect.into_path(0.1);
            let inner = self.affine.to_kurbo()
                * rect
                    .inset(kurbo::Insets::uniform_xy(inset, 0.))
                    .into_path(0.1);
            (outer, inner)
        };

        cx.set_paint(Self::CURSOR_OUTLINE_COLOR);
        cx.fill_path(&cursor_outer);
        cx.set_paint(Self::CURSOR_COLOR);
        cx.fill_path(&cursor_inner);

        Ok(())
    }

    pub fn draw_text_selection(
        &self,
        cx: &mut RenderContext,
        cursor: &GraphemeCursor,
        selection_cursor: &GraphemeCursor,
        camera: &Camera,
    ) {
        const OUTLINE_COLOR: Color = color::GNOME_BLUES[2];
        const FILL_COLOR: Color = color::GNOME_BLUES[1].with_a8(25);
        let outline_width = 1.5 / camera.total_zoom();
        let layout = self.build_text_layout();

        for rect in selection_rects(&layout, cursor, selection_cursor) {
            let outline = self.affine.to_kurbo() * rect.into_path(0.1);

            cx.set_paint(FILL_COLOR);
            cx.fill_path(&outline);
            cx.set_paint(OUTLINE_COLOR);
            cx.set_stroke(kurbo::Stroke::new(outline_width));
            cx.stroke_path(&outline);
        }
    }

    pub fn get_text_slice_for_range(&self, range: Range<usize>) -> &str {
        &self.text[range]
    }

    /// Get a cursor matching best for the given coordinate.
    ///
    /// `coord` must be in global coordinate space.
    pub fn get_cursor_for_global_coord(&self, coord: Vector2) -> GraphemeCursor {
        let layout = self.build_text_layout();
        let coord = self
            .affine
            .inverse()
            .transform_point2(coord)
            .to_kurbo_point();
        let cursor = parley::Cursor::from_point(&layout, coord.x as f32, coord.y as f32);
        GraphemeCursor::new(cursor.index(), self.text.len(), true)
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

            // Can't panic, we are providing the entire text
            if let Some(prev_pos) = cursor.prev_boundary(&self.text, 0).unwrap() {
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

            // Can't panic, we are providing the entire text
            if let Some(next_pos) = cursor.clone().next_boundary(&self.text, 0).unwrap() {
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

        self.translate_attrs_after_cursor(
            cursor.cur_cursor(),
            -(cursor_range.end as i32 - cursor_range.start as i32) + replace_text.len() as i32,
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
                    attr.range.start = attr
                        .range
                        .start
                        .saturating_sub(offset.unsigned_abs() as usize);
                    attr.range.end = attr
                        .range
                        .end
                        .saturating_sub(offset.unsigned_abs() as usize);
                }
            } else if attr.range.end > from_pos {
                if offset >= 0 {
                    attr.range.end = attr
                        .range
                        .end
                        .saturating_add(offset.unsigned_abs() as usize);
                } else {
                    attr.range.end = attr
                        .range
                        .end
                        .saturating_sub(offset.unsigned_abs() as usize);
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
        // Can't panic, we are providing the entire text
        cursor.prev_boundary(&self.text, 0).unwrap();
    }

    pub fn move_cursor_forward(&self, cursor: &mut GraphemeCursor) {
        // Can't panic, we are providing the entire text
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
        let layout = self.build_text_layout();
        let Some(cluster) = parley::Cluster::from_byte_index(&layout, cursor.cur_cursor()) else {
            return;
        };
        cursor.set_cursor(cluster.line().text_range().start);
    }

    pub fn move_cursor_line_end(&self, cursor: &mut GraphemeCursor) {
        let layout = self.build_text_layout();
        let Some(cluster) = parley::Cluster::from_byte_index(&layout, cursor.cur_cursor()) else {
            return;
        };
        cursor.set_cursor(cluster.line().text_range().end);
    }

    pub fn move_cursor_line_down(&self, cursor: &mut GraphemeCursor) {
        let layout = self.build_text_layout();

        for (line, next_line) in layout.lines().tuple_windows() {
            if line.text_range().contains(&cursor.cur_cursor()) {
                let Some(cluster) = parley::Cluster::from_byte_index(&layout, cursor.cur_cursor())
                else {
                    break;
                };
                let Some(x) = cluster.visual_offset() else {
                    break;
                };
                let y = (next_line.metrics().block_min_coord + next_line.metrics().block_max_coord)
                    / 2.;
                let idx = parley::Cursor::from_point(&layout, x, y).index();
                cursor.set_cursor(idx);
                break;
            }
        }
    }

    pub fn move_cursor_line_up(&self, cursor: &mut GraphemeCursor) {
        let layout = self.build_text_layout();

        for (prev_line, line) in layout.lines().tuple_windows() {
            if line.text_range().contains(&cursor.cur_cursor()) {
                let Some(cluster) = parley::Cluster::from_byte_index(&layout, cursor.cur_cursor())
                else {
                    break;
                };
                let Some(x) = cluster.visual_offset() else {
                    break;
                };
                let y = (prev_line.metrics().block_min_coord + prev_line.metrics().block_max_coord)
                    / 2.;
                let idx = parley::Cursor::from_point(&layout, x, y).index();
                cursor.set_cursor(idx);
                break;
            }
        }
    }
}

fn draw_decoration(
    cx: &mut RenderContext,
    color: Color,
    glyph_run: &parley::GlyphRun<'_, Color>,
    offset: f32,
    size: f32,
) {
    let x0 = glyph_run.offset();
    let x1 = x0 + glyph_run.advance();
    let y0 = glyph_run.baseline() - offset;
    let y1 = y0 + size;
    let rect = kurbo::Rect::new(x0 as f64, y0 as f64, x1 as f64, y1 as f64);
    cx.set_paint(color);
    cx.fill_rect(&rect);
}

fn get_intersecting_attrs_for_range(
    range: &Range<usize>,
    attrs: Vec<RangedTextAttribute>,
) -> (Vec<RangedTextAttribute>, Vec<RangedTextAttribute>) {
    attrs
        .into_iter()
        .partition(|attr| attr.range.end > range.start && attr.range.start < range.end)
}

fn remove_intersecting_attrs_in_range(
    range: &Range<usize>,
    attrs: Vec<RangedTextAttribute>,
) -> Vec<RangedTextAttribute> {
    attrs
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

fn selection_rects(
    layout: &parley::Layout<Color>,
    cur_cursor: &GraphemeCursor,
    selection_cursor: &GraphemeCursor,
) -> impl Iterator<Item = kurbo::Rect> {
    let range = if selection_cursor.cur_cursor() >= cur_cursor.cur_cursor() {
        cur_cursor.cur_cursor()..selection_cursor.cur_cursor()
    } else {
        selection_cursor.cur_cursor()..cur_cursor.cur_cursor()
    };
    let selection = parley::Selection::new(
        parley::Cursor::from_byte_index(layout, range.start, parley::Affinity::Downstream),
        parley::Cursor::from_byte_index(layout, range.end, parley::Affinity::Downstream),
    );
    selection
        .geometry(layout)
        .into_iter()
        .map(|(b, _)| kurbo::Rect::new(b.x0, b.y0, b.x1, b.y1))
}
