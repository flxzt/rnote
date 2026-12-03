//! Model Context Protocol (MCP) types and Engine inspection/mutation helpers.
//!
//! Shared between `rnote-ui` (live open canvas IPC) and `rnote-cli` (stdio MCP server
//! supporting both live open tabs and closed `.rnote` files on disk).

use crate::WidgetFlags;
use crate::engine::Engine;
use crate::store::StrokeKey;
use crate::store::chrono_comp::StrokeLayer;
use crate::strokes::textstroke::TextStyle;
use crate::strokes::{ShapeStroke, Stroke, TextStroke};
use p2d::bounding_volume::Aabb;
use p2d::glamx::DAffine2;
use p2d::math::Vector2;
use p2d::shape::Cuboid;
use rnote_compose::shapes::{Arrow, Ellipse, Line, Polygon, Rectangle, Shape, Shapeable};
use rnote_compose::style::smooth::SmoothOptions;
use rnote_compose::{Color, Style};
use serde::{Deserialize, Serialize};
use slotmap::{Key, KeyData};
use std::path::PathBuf;
use std::time::Instant;

/// Returns the default local Unix domain socket path for live `rnote-ui` IPC.
pub fn default_ipc_socket_path() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("rnote-mcp.sock")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpDocumentInfo {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub format_width: f64,
    pub format_height: f64,
    pub format_dpi: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpCameraInfo {
    pub viewport: [f64; 4],
    pub zoom: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum McpStrokeDetails {
    Text {
        text: String,
        x: f64,
        y: f64,
        font_size: f64,
        markdown_enabled: bool,
        color: [f64; 4],
    },
    Shape {
        shape_kind: String,
        summary: String,
        color: Option<[f64; 4]>,
    },
    Brush {
        n_segments: usize,
        stroke_width: f64,
        color: Option<[f64; 4]>,
    },
    Image {
        width: f64,
        height: f64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpStrokeSummary {
    pub id: u64,
    pub kind: String,
    pub bounds: [f64; 4],
    pub details: McpStrokeDetails,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpDocumentContext {
    pub document: McpDocumentInfo,
    pub camera: McpCameraInfo,
    pub stroke_count: usize,
    pub strokes: Vec<McpStrokeSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "shape_type", rename_all = "snake_case")]
pub enum McpShapeSpec {
    Line {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    },
    Arrow {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    },
    Rectangle {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[serde(default)]
        angle_rad: f64,
    },
    Ellipse {
        cx: f64,
        cy: f64,
        rx: f64,
        ry: f64,
        #[serde(default)]
        angle_rad: f64,
    },
    Polygon {
        points: Vec<[f64; 2]>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum McpMutation {
    AddText {
        text: String,
        x: f64,
        y: f64,
        #[serde(default)]
        font_size: Option<f64>,
        #[serde(default)]
        color: Option<[f64; 4]>,
        #[serde(default)]
        max_width: Option<f64>,
        #[serde(default)]
        markdown_enabled: Option<bool>,
    },
    AddShape {
        shape: McpShapeSpec,
        #[serde(default)]
        stroke_width: Option<f64>,
        #[serde(default)]
        stroke_color: Option<[f64; 4]>,
        #[serde(default)]
        fill_color: Option<[f64; 4]>,
    },
    UpdateText {
        stroke_id: u64,
        text: String,
    },
    DeleteStrokes {
        stroke_ids: Vec<u64>,
    },
    AddHtmlGraphic {
        html: String,
        #[serde(default)]
        css: String,
        #[serde(default)]
        js: String,
        x: f64,
        y: f64,
        #[serde(default)]
        width: Option<f64>,
        #[serde(default)]
        height: Option<f64>,
        #[serde(default)]
        animated: Option<bool>,
        #[serde(default)]
        fps: Option<u8>,
        #[serde(default)]
        duration_ms: Option<u32>,
    },
    UpdateHtmlGraphic {
        stroke_id: u64,
        #[serde(default)]
        html: Option<String>,
        #[serde(default)]
        css: Option<String>,
        #[serde(default)]
        js: Option<String>,
        #[serde(default)]
        width: Option<f64>,
        #[serde(default)]
        height: Option<f64>,
        #[serde(default)]
        animated: Option<bool>,
        #[serde(default)]
        fps: Option<u8>,
        #[serde(default)]
        duration_ms: Option<u32>,
    },
    EditPage {
        page_index: usize,
        target: String,
        replacement: String,
    },
    WritePage {
        page_index: usize,
        html: String,
    },
    MoveStrokes {
        stroke_ids: Vec<u64>,
        dx: f64,
        dy: f64,
    },
    EditShape {
        stroke_id: u64,
        #[serde(default)]
        shape: Option<McpShapeSpec>,
        #[serde(default)]
        stroke_width: Option<f64>,
        #[serde(default)]
        stroke_color: Option<[f64; 4]>,
        #[serde(default)]
        fill_color: Option<[f64; 4]>,
    },
    SetBackground {
        #[serde(default)]
        color: Option<[f64; 4]>,
        #[serde(default)]
        pattern: Option<String>,
        #[serde(default)]
        pattern_size: Option<[f64; 2]>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpMutationResult {
    pub affected_stroke_ids: Vec<u64>,
    pub stroke_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpOpenTabInfo {
    pub window_index: usize,
    pub tab_index: usize,
    pub is_active: bool,
    pub title: String,
    pub file_path: Option<String>,
    pub unsaved_changes: bool,
    pub stroke_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum McpIpcRequest {
    ListOpenTabs,
    InspectTab {
        tab_index: Option<usize>,
    },
    RenderTabPng {
        tab_index: Option<usize>,
        bitmap_scalefactor: Option<f64>,
    },
    RenderTabPagePng {
        tab_index: Option<usize>,
        page_index: usize,
        bitmap_scalefactor: Option<f64>,
    },
    MutateTab {
        tab_index: Option<usize>,
        mutation: McpMutation,
    },
    ExecuteTool {
        tab_index: Option<usize>,
        name: String,
        args: serde_json::Value,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpIpcResponse {
    pub ok: bool,
    pub data: Option<serde_json::Value>,
    pub error: Option<String>,
}

impl McpIpcResponse {
    pub fn ok(value: impl Serialize) -> Self {
        match serde_json::to_value(value) {
            Ok(data) => Self {
                ok: true,
                data: Some(data),
                error: None,
            },
            Err(e) => Self::err(format!("Failed to serialize response: {e}")),
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(message.into()),
        }
    }
}

fn color_to_arr(c: Color) -> [f64; 4] {
    [c.r, c.g, c.b, c.a]
}

fn arr_to_color(a: [f64; 4]) -> Color {
    Color::new(
        a[0].clamp(0.0, 1.0),
        a[1].clamp(0.0, 1.0),
        a[2].clamp(0.0, 1.0),
        a[3].clamp(0.0, 1.0),
    )
}

fn aabb_to_arr(aabb: Aabb) -> [f64; 4] {
    [aabb.mins.x, aabb.mins.y, aabb.maxs.x, aabb.maxs.y]
}

fn key_to_u64(key: StrokeKey) -> u64 {
    key.data().as_ffi()
}

pub fn stroke_key_to_u64(key: StrokeKey) -> u64 {
    key_to_u64(key)
}

fn u64_to_key(id: u64) -> StrokeKey {
    StrokeKey::from(KeyData::from_ffi(id))
}

/// Inspects an `Engine` and returns a structured summary of its document, camera, and strokes.
pub fn inspect_engine(engine: &Engine) -> McpDocumentContext {
    let doc = &engine.document;
    let vp = engine.camera.viewport();
    let keys = engine.store.stroke_keys_as_rendered();
    let mut strokes = Vec::with_capacity(keys.len());

    for key in keys {
        let Some(stroke) = engine.store.get_stroke_ref(key) else {
            continue;
        };
        let bounds = aabb_to_arr(stroke.bounds());
        let (kind, details) = match stroke {
            Stroke::TextStroke(ts) => {
                let pos = ts.affine.translation;
                (
                    "text".to_string(),
                    McpStrokeDetails::Text {
                        text: ts.text.clone(),
                        x: pos.x,
                        y: pos.y,
                        font_size: ts.text_style.font_size,
                        markdown_enabled: ts.text_style.markdown_enabled,
                        color: color_to_arr(ts.text_style.color),
                    },
                )
            }
            Stroke::ShapeStroke(ss) => {
                let (shape_kind, summary) = describe_shape(&ss.shape);
                (
                    "shape".to_string(),
                    McpStrokeDetails::Shape {
                        shape_kind,
                        summary,
                        color: ss.style.stroke_color().map(color_to_arr),
                    },
                )
            }
            Stroke::BrushStroke(bs) => (
                "brush".to_string(),
                McpStrokeDetails::Brush {
                    n_segments: bs.path.segments.len(),
                    stroke_width: bs.style.stroke_width(),
                    color: bs.style.stroke_color().map(color_to_arr),
                },
            ),
            Stroke::VectorImage(vi) => {
                let ext = vi.rectangle.cuboid.half_extents * 2.0;
                (
                    "vector_image".to_string(),
                    McpStrokeDetails::Image {
                        width: ext.x,
                        height: ext.y,
                    },
                )
            }
            Stroke::BitmapImage(bi) => {
                let ext = bi.rectangle.cuboid.half_extents * 2.0;
                (
                    "bitmap_image".to_string(),
                    McpStrokeDetails::Image {
                        width: ext.x,
                        height: ext.y,
                    },
                )
            }
        };

        strokes.push(McpStrokeSummary {
            id: key_to_u64(key),
            kind,
            bounds,
            details,
        });
    }

    McpDocumentContext {
        document: McpDocumentInfo {
            x: doc.x,
            y: doc.y,
            width: doc.width,
            height: doc.height,
            format_width: doc.config.format.width(),
            format_height: doc.config.format.height(),
            format_dpi: doc.config.format.dpi(),
        },
        camera: McpCameraInfo {
            viewport: aabb_to_arr(vp),
            zoom: engine.camera.zoom(),
        },
        stroke_count: strokes.len(),
        strokes,
    }
}

fn describe_shape(shape: &Shape) -> (String, String) {
    match shape {
        Shape::Line(l) => (
            "line".to_string(),
            format!(
                "({:.1}, {:.1}) -> ({:.1}, {:.1})",
                l.start.x, l.start.y, l.end.x, l.end.y
            ),
        ),
        Shape::Arrow(a) => (
            "arrow".to_string(),
            format!(
                "({:.1}, {:.1}) -> ({:.1}, {:.1})",
                a.start.x, a.start.y, a.tip.x, a.tip.y
            ),
        ),
        Shape::Rectangle(r) => {
            let ext = r.cuboid.half_extents * 2.0;
            let c = r.affine.translation;
            (
                "rectangle".to_string(),
                format!(
                    "center=({:.1}, {:.1}) size={:.1}x{:.1}",
                    c.x, c.y, ext.x, ext.y
                ),
            )
        }
        Shape::Ellipse(e) => {
            let c = e.affine.translation;
            (
                "ellipse".to_string(),
                format!(
                    "center=({:.1}, {:.1}) radii=({:.1}, {:.1})",
                    c.x, c.y, e.radii.x, e.radii.y
                ),
            )
        }
        Shape::Polygon(p) => (
            "polygon".to_string(),
            format!("{} vertices", p.path.len() + 1),
        ),
        Shape::Polyline(p) => (
            "polyline".to_string(),
            format!("{} vertices", p.path.len() + 1),
        ),
        Shape::QuadraticBezier(_) => ("quad_bezier".to_string(), "quadratic bezier".to_string()),
        Shape::CubicBezier(_) => ("cubic_bezier".to_string(), "cubic bezier".to_string()),
    }
}

fn ensure_finite(value: f64, name: &str) -> anyhow::Result<f64> {
    if !value.is_finite() {
        anyhow::bail!("'{name}' must be a finite number");
    }
    Ok(value)
}

fn build_shape(spec: McpShapeSpec) -> anyhow::Result<Shape> {
    match spec {
        McpShapeSpec::Line { x1, y1, x2, y2 } => Ok(Shape::Line(Line {
            start: Vector2::new(ensure_finite(x1, "x1")?, ensure_finite(y1, "y1")?),
            end: Vector2::new(ensure_finite(x2, "x2")?, ensure_finite(y2, "y2")?),
        })),
        McpShapeSpec::Arrow { x1, y1, x2, y2 } => Ok(Shape::Arrow(Arrow {
            start: Vector2::new(ensure_finite(x1, "x1")?, ensure_finite(y1, "y1")?),
            tip: Vector2::new(ensure_finite(x2, "x2")?, ensure_finite(y2, "y2")?),
        })),
        McpShapeSpec::Rectangle {
            x,
            y,
            width,
            height,
            angle_rad,
        } => {
            ensure_finite(x, "x")?;
            ensure_finite(y, "y")?;
            ensure_finite(width, "width")?;
            ensure_finite(height, "height")?;
            ensure_finite(angle_rad, "angle_rad")?;
            if width <= 0.0 || height <= 0.0 {
                anyhow::bail!("Rectangle width and height must be positive");
            }
            let half = Vector2::new(width * 0.5, height * 0.5);
            let center = Vector2::new(x + half.x, y + half.y);
            Ok(Shape::Rectangle(Rectangle {
                cuboid: Cuboid::new(half),
                affine: DAffine2::from_translation(center) * DAffine2::from_angle(angle_rad),
            }))
        }
        McpShapeSpec::Ellipse {
            cx,
            cy,
            rx,
            ry,
            angle_rad,
        } => {
            ensure_finite(cx, "cx")?;
            ensure_finite(cy, "cy")?;
            ensure_finite(rx, "rx")?;
            ensure_finite(ry, "ry")?;
            ensure_finite(angle_rad, "angle_rad")?;
            if rx <= 0.0 || ry <= 0.0 {
                anyhow::bail!("Ellipse radii must be positive");
            }
            Ok(Shape::Ellipse(Ellipse {
                radii: Vector2::new(rx, ry),
                affine: DAffine2::from_translation(Vector2::new(cx, cy))
                    * DAffine2::from_angle(angle_rad),
            }))
        }
        McpShapeSpec::Polygon { points } => {
            if points.len() < 3 {
                anyhow::bail!("Polygon requires at least 3 points");
            }
            for [px, py] in &points {
                ensure_finite(*px, "points[].x")?;
                ensure_finite(*py, "points[].y")?;
            }
            let start = Vector2::new(points[0][0], points[0][1]);
            let path = points[1..]
                .iter()
                .map(|p| Vector2::new(p[0], p[1]))
                .collect();
            Ok(Shape::Polygon(Polygon { start, path }))
        }
    }
}

/// Applies an `McpMutation` to `Engine`, updating geometry, rendering, autoexpand, and undo history.
pub fn apply_mutation(
    engine: &mut Engine,
    mutation: McpMutation,
) -> anyhow::Result<(McpMutationResult, WidgetFlags)> {
    let mut widget_flags = WidgetFlags::default();
    let mut affected = Vec::new();

    match mutation {
        McpMutation::AddText {
            text,
            x,
            y,
            font_size,
            color,
            max_width,
            markdown_enabled,
        } => {
            ensure_finite(x, "x")?;
            ensure_finite(y, "y")?;
            let mut style = TextStyle::default();
            if let Some(fs) = font_size {
                ensure_finite(fs, "font_size")?;
                style.font_size = fs.clamp(TextStyle::FONT_SIZE_MIN, TextStyle::FONT_SIZE_MAX);
            }
            if let Some(c) = color {
                style.color = arr_to_color(c);
            }
            if let Some(mw) = max_width {
                ensure_finite(mw, "max_width")?;
                style.set_max_width(Some(mw.max(50.0)));
            }
            style.markdown_enabled = markdown_enabled.unwrap_or(true);

            let text_stroke = TextStroke::new(text, Vector2::new(x, y), style);
            let key = engine.store.insert_stroke(
                Stroke::TextStroke(text_stroke),
                Some(StrokeLayer::UserLayer(0)),
            );
            engine.store.update_geometry_for_stroke(key);
            engine.store.regenerate_rendering_for_stroke_threaded(
                engine.engine_tasks_tx(),
                key,
                engine.camera.viewport(),
                engine.camera.image_scale(),
            );
            affected.push(key_to_u64(key));
        }
        McpMutation::AddShape {
            shape,
            stroke_width,
            stroke_color,
            fill_color,
        } => {
            let built_shape = build_shape(shape)?;
            let mut smooth = SmoothOptions::default();
            if let Some(w) = stroke_width {
                ensure_finite(w, "stroke_width")?;
                smooth.stroke_width = w.clamp(0.1, 500.0);
            }
            if let Some(c) = stroke_color {
                smooth.stroke_color = Some(arr_to_color(c));
            }
            if let Some(f) = fill_color {
                smooth.fill_color = Some(arr_to_color(f));
            }
            let shape_stroke = ShapeStroke::new(built_shape, Style::Smooth(smooth));
            let key = engine.store.insert_stroke(
                Stroke::ShapeStroke(shape_stroke),
                Some(StrokeLayer::UserLayer(0)),
            );
            engine.store.update_geometry_for_stroke(key);
            engine.store.regenerate_rendering_for_stroke_threaded(
                engine.engine_tasks_tx(),
                key,
                engine.camera.viewport(),
                engine.camera.image_scale(),
            );
            affected.push(key_to_u64(key));
        }
        McpMutation::UpdateText { stroke_id, text } => {
            let key = u64_to_key(stroke_id);
            if engine.store.trashed(key) != Some(false) {
                anyhow::bail!("Stroke {stroke_id} not found or has been deleted");
            }
            let Some(Stroke::TextStroke(ts)) = engine.store.get_stroke_mut(key) else {
                anyhow::bail!("Stroke {stroke_id} not found or is not a TextStroke");
            };
            ts.text = text;
            // Clear ranged attributes whose byte indices referred to the previous string.
            ts.text_style.ranged_text_attributes.clear();
            engine.store.update_geometry_for_stroke(key);
            engine.store.regenerate_rendering_for_stroke_threaded(
                engine.engine_tasks_tx(),
                key,
                engine.camera.viewport(),
                engine.camera.image_scale(),
            );
            affected.push(stroke_id);
        }
        McpMutation::DeleteStrokes { stroke_ids } => {
            let mut seen = std::collections::HashSet::with_capacity(stroke_ids.len());
            let keys: Vec<StrokeKey> = stroke_ids
                .iter()
                .copied()
                .filter(|id| seen.insert(*id))
                .map(u64_to_key)
                .filter(|k| {
                    engine.store.trashed(*k) == Some(false)
                        && engine.store.get_stroke_ref(*k).is_some()
                })
                .collect();
            if keys.is_empty() {
                anyhow::bail!("No matching active strokes found for deletion");
            }
            for &k in &keys {
                affected.push(key_to_u64(k));
            }
            engine.store.set_trashed_keys(&keys, true);
        }
        McpMutation::AddHtmlGraphic {
            html,
            css,
            js,
            x,
            y,
            width,
            height,
            animated,
            fps,
            duration_ms,
        } => {
            ensure_finite(x, "x")?;
            ensure_finite(y, "y")?;
            let w = ensure_finite(width.unwrap_or(480.0), "width")?;
            let h = ensure_finite(height.unwrap_or(320.0), "height")?;
            let stroke = crate::html_render::render_html_artifact(
                &html,
                &css,
                &js,
                Vector2::new(x, y),
                w,
                h,
                animated,
                fps.unwrap_or(15),
                duration_ms.unwrap_or(3000),
            )?;
            return insert_rendered_stroke(engine, stroke);
        }
        McpMutation::UpdateHtmlGraphic {
            stroke_id,
            html,
            css,
            js,
            width,
            height,
            animated,
            fps,
            duration_ms,
        } => {
            let spec = prepare_update_html_graphic(
                engine,
                stroke_id,
                html,
                css,
                js,
                width,
                height,
                animated,
                fps,
                duration_ms,
            )?;
            let stroke = crate::html_render::render_html_artifact(
                &spec.html,
                &spec.css,
                &spec.js,
                Vector2::new(spec.x, spec.y),
                spec.width,
                spec.height,
                spec.animated,
                spec.fps,
                spec.duration_ms,
            )?;
            return replace_rendered_stroke(engine, stroke_id, stroke);
        }
        McpMutation::EditPage {
            page_index,
            target,
            replacement,
        } => {
            let new_html = apply_edit_page_target(engine, page_index, &target, &replacement)?;
            return crate::page_html::sync_page_html(engine, page_index, &new_html);
        }
        McpMutation::WritePage { page_index, html } => {
            return crate::page_html::sync_page_html(engine, page_index, &html);
        }
        McpMutation::MoveStrokes { stroke_ids, dx, dy } => {
            ensure_finite(dx, "dx")?;
            ensure_finite(dy, "dy")?;
            let mut seen = std::collections::HashSet::with_capacity(stroke_ids.len());
            let keys: Vec<StrokeKey> = stroke_ids
                .iter()
                .copied()
                .filter(|id| seen.insert(*id))
                .map(u64_to_key)
                .filter(|k| {
                    engine.store.trashed(*k) == Some(false)
                        && engine.store.get_stroke_ref(*k).is_some()
                })
                .collect();
            if keys.is_empty() {
                anyhow::bail!("No matching active strokes found to move");
            }
            let offset = Vector2::new(dx, dy);
            engine.store.translate_strokes(&keys, offset);
            engine.store.translate_strokes_images(&keys, offset);
            engine.store.update_geometry_for_strokes(&keys);
            engine.store.regenerate_rendering_for_strokes_threaded(
                engine.engine_tasks_tx(),
                &keys,
                engine.camera.viewport(),
                engine.camera.image_scale(),
            );
            for k in keys {
                affected.push(key_to_u64(k));
            }
        }
        McpMutation::EditShape {
            stroke_id,
            shape,
            stroke_width,
            stroke_color,
            fill_color,
        } => {
            let key = u64_to_key(stroke_id);
            if engine.store.trashed(key) != Some(false) {
                anyhow::bail!("Stroke {stroke_id} not found or has been deleted");
            }
            let built_shape = shape.map(build_shape).transpose()?;
            if let Some(w) = stroke_width {
                ensure_finite(w, "stroke_width")?;
            }
            let Some(Stroke::ShapeStroke(ss)) = engine.store.get_stroke_mut(key) else {
                anyhow::bail!("Stroke {stroke_id} not found or is not a ShapeStroke");
            };
            if let Some(new_shape) = built_shape {
                ss.shape = new_shape;
            }
            if let Some(w) = stroke_width {
                ss.style.set_stroke_width(w.clamp(0.1, 500.0));
            }
            if stroke_color.is_some() || fill_color.is_some() {
                match &mut ss.style {
                    Style::Smooth(opts) => {
                        if let Some(c) = stroke_color {
                            opts.stroke_color = Some(arr_to_color(c));
                        }
                        if let Some(f) = fill_color {
                            opts.fill_color = Some(arr_to_color(f));
                        }
                    }
                    Style::Rough(opts) => {
                        if let Some(c) = stroke_color {
                            opts.stroke_color = Some(arr_to_color(c));
                        }
                        if let Some(f) = fill_color {
                            opts.fill_color = Some(arr_to_color(f));
                        }
                    }
                    Style::Textured(opts) => {
                        if let Some(c) = stroke_color {
                            opts.stroke_color = Some(arr_to_color(c));
                        }
                    }
                }
            }
            engine.store.update_geometry_for_stroke(key);
            engine.store.regenerate_rendering_for_stroke_threaded(
                engine.engine_tasks_tx(),
                key,
                engine.camera.viewport(),
                engine.camera.image_scale(),
            );
            affected.push(stroke_id);
        }
        McpMutation::SetBackground {
            color,
            pattern,
            pattern_size,
        } => {
            if let Some(c) = color {
                engine.document.config.background.color = arr_to_color(c);
            }
            if let Some(pat) = pattern {
                use crate::document::background::PatternStyle;
                engine.document.config.background.pattern = match pat.as_str() {
                    "none" => PatternStyle::None,
                    "lines" => PatternStyle::Lines,
                    "grid" => PatternStyle::Grid,
                    "dots" => PatternStyle::Dots,
                    other => anyhow::bail!(
                        "Unsupported background pattern '{other}' (expected none|lines|grid|dots)"
                    ),
                };
            }
            if let Some([pw, ph]) = pattern_size {
                ensure_finite(pw, "pattern_size[0]")?;
                ensure_finite(ph, "pattern_size[1]")?;
                engine.document.config.background.pattern_size =
                    Vector2::new(pw.max(4.0), ph.max(4.0));
            }
            widget_flags |= engine.background_rendering_regenerate();
            widget_flags.resize = true;
        }
    }

    widget_flags |= engine.current_pen_update_state();
    widget_flags |= engine.doc_resize_autoexpand();
    widget_flags |= engine.record(Instant::now());
    widget_flags.store_modified = true;
    widget_flags.redraw = true;

    let stroke_count = engine.store.stroke_keys_as_rendered().len();
    Ok((
        McpMutationResult {
            affected_stroke_ids: affected,
            stroke_count,
        },
        widget_flags,
    ))
}

/// Renders an HTML/CSS/SVG/JS graphic onto a `Stroke` off the main thread.
pub fn render_html_graphic_at(
    html: &str,
    css: &str,
    js: &str,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> anyhow::Result<Stroke> {
    crate::html_render::render_html_graphic(html, css, js, Vector2::new(x, y), width, height)
}

/// Renders an HTML/CSS/SVG/JS artifact with optional animation parameters on a background thread.
#[allow(clippy::too_many_arguments)]
pub fn render_html_artifact_at(
    html: &str,
    css: &str,
    js: &str,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    animated: Option<bool>,
    fps: u8,
    duration_ms: u32,
) -> anyhow::Result<Stroke> {
    crate::html_render::render_html_artifact(
        html,
        css,
        js,
        Vector2::new(x, y),
        width,
        height,
        animated,
        fps,
        duration_ms,
    )
}

/// Merged parameters for updating an existing HTML/SVG artifact stroke.
#[derive(Debug, Clone)]
pub struct HtmlArtifactUpdateSpec {
    pub html: String,
    pub css: String,
    pub js: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub animated: Option<bool>,
    pub fps: u8,
    pub duration_ms: u32,
}

/// Reads an existing artifact stroke's source and merges optional partial updates.
#[allow(clippy::too_many_arguments)]
pub fn prepare_update_html_graphic(
    engine: &Engine,
    stroke_id: u64,
    html: Option<String>,
    css: Option<String>,
    js: Option<String>,
    width: Option<f64>,
    height: Option<f64>,
    animated: Option<bool>,
    fps: Option<u8>,
    duration_ms: Option<u32>,
) -> anyhow::Result<HtmlArtifactUpdateSpec> {
    let key = u64_to_key(stroke_id);
    if engine.store.trashed(key).unwrap_or(true) {
        anyhow::bail!("Stroke {stroke_id} does not exist or is trashed");
    }
    let stroke = engine
        .store
        .get_stroke_ref(key)
        .ok_or_else(|| anyhow::anyhow!("Stroke {stroke_id} not found"))?;
    let src = stroke
        .html_source()
        .ok_or_else(|| anyhow::anyhow!("Stroke {stroke_id} is not an editable HTML/SVG artifact"))?;
    let bounds = stroke.bounds();
    let w = ensure_finite(width.unwrap_or(src.width), "width")?;
    let h = ensure_finite(height.unwrap_or(src.height), "height")?;
    Ok(HtmlArtifactUpdateSpec {
        html: html.unwrap_or_else(|| src.html.clone()),
        css: css.unwrap_or_else(|| src.css.clone()),
        js: js.unwrap_or_else(|| src.js.clone()),
        x: bounds.mins[0],
        y: bounds.mins[1],
        width: w,
        height: h,
        animated: animated.or(Some(src.animated)),
        fps: fps.unwrap_or(src.fps),
        duration_ms: duration_ms.unwrap_or(src.duration_ms),
    })
}

/// Replaces `target` with `replacement` in the exported HTML of `page_index`.
pub fn apply_edit_page_target(
    engine: &Engine,
    page_index: usize,
    target: &str,
    replacement: &str,
) -> anyhow::Result<String> {
    if target.is_empty() {
        anyhow::bail!("'target' must not be empty");
    }
    let current = crate::page_html::export_page_html(engine, page_index, false)?;
    if !current.contains(target) {
        anyhow::bail!(
            "'target' snippet not found on page {page_index}. Call rnote_read_page first to inspect exact HTML."
        );
    }
    Ok(current.replacen(target, replacement, 1))
}

/// Replaces an existing artifact stroke (`old_stroke_id`) with a newly rendered `Stroke`,
/// recording undo history and updating rendering.
pub fn replace_rendered_stroke(
    engine: &mut Engine,
    old_stroke_id: u64,
    stroke: Stroke,
) -> anyhow::Result<(McpMutationResult, WidgetFlags)> {
    let old_key = u64_to_key(old_stroke_id);
    if engine.store.trashed(old_key) != Some(false)
        || engine.store.get_stroke_ref(old_key).is_none()
    {
        anyhow::bail!("Stroke {old_stroke_id} not found or has been deleted");
    }
    engine.store.set_trashed(old_key, true);
    insert_rendered_stroke(engine, stroke)
}

/// Inserts a pre-rendered `Stroke` (e.g. from `render_html_graphic_at` on a worker thread)
/// into `engine` with full undo recording, auto-expand, and rendering scheduling.
pub fn insert_rendered_stroke(
    engine: &mut Engine,
    stroke: Stroke,
) -> anyhow::Result<(McpMutationResult, WidgetFlags)> {
    let mut widget_flags = WidgetFlags::default();
    let key = engine.store.insert_stroke(stroke, None);
    engine.store.regenerate_rendering_for_stroke_threaded(
        engine.engine_tasks_tx(),
        key,
        engine.camera.viewport(),
        engine.camera.image_scale(),
    );
    widget_flags |= engine.current_pen_update_state();
    widget_flags |= engine.doc_resize_autoexpand();
    widget_flags |= engine.record(Instant::now());
    widget_flags.store_modified = true;
    widget_flags.redraw = true;
    let stroke_count = engine.store.stroke_keys_as_rendered().len();
    Ok((
        McpMutationResult {
            affected_stroke_ids: vec![key_to_u64(key)],
            stroke_count,
        },
        widget_flags,
    ))
}

/// Returns OpenAI/OpenRouter-compatible function tool definitions for direct Engine editing.
pub fn openai_tools_schema() -> serde_json::Value {
    use serde_json::json;
    let shape_schema = json!({
        "type": "object",
        "description": "Shape spec tagged by 'shape_type': 'line' ({shape_type:'line', x1, y1, x2, y2}), 'arrow' ({shape_type:'arrow', x1, y1, x2, y2}), 'rectangle' ({shape_type:'rectangle', x, y, width, height, angle_rad?}), 'ellipse' ({shape_type:'ellipse', cx, cy, rx, ry, angle_rad?}), or 'polygon' ({shape_type:'polygon', points:[[x,y],...]}).",
        "required": ["shape_type"],
        "properties": {
            "shape_type": { "type": "string", "enum": ["line", "arrow", "rectangle", "ellipse", "polygon"] },
            "x1": { "type": "number" },
            "y1": { "type": "number" },
            "x2": { "type": "number" },
            "y2": { "type": "number" },
            "x": { "type": "number" },
            "y": { "type": "number" },
            "width": { "type": "number" },
            "height": { "type": "number" },
            "cx": { "type": "number" },
            "cy": { "type": "number" },
            "rx": { "type": "number" },
            "ry": { "type": "number" },
            "angle_rad": { "type": "number" },
            "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 } }
        }
    });
    let tools = [
        ("rnote_get_document_context", "Inspect the current note's document dimensions, viewport, and all strokes (IDs, text/Markdown/LaTeX content, shapes, bounds).", json!({ "type": "object", "properties": {} })),
        ("rnote_search_text", "Case-insensitive search across all text/Markdown/LaTeX strokes in the current note.", json!({ "type": "object", "required": ["query"], "properties": { "query": { "type": "string" } } })),
        ("rnote_add_text", "Add a text, Markdown, or LaTeX block at (x, y).", json!({ "type": "object", "required": ["text", "x", "y"], "properties": { "text": { "type": "string" }, "x": { "type": "number" }, "y": { "type": "number" }, "font_size": { "type": "number" }, "color": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 }, "max_width": { "type": "number" }, "markdown_enabled": { "type": "boolean" } } })),
        ("rnote_update_text", "Update the text/Markdown/LaTeX of an existing text stroke by stroke_id.", json!({ "type": "object", "required": ["stroke_id", "text"], "properties": { "stroke_id": { "type": "integer" }, "text": { "type": "string" } } })),
        ("rnote_add_shape", "Add a geometric shape (line, arrow, rectangle, ellipse, polygon).", json!({ "type": "object", "required": ["shape"], "properties": { "shape": shape_schema, "stroke_width": { "type": "number" }, "stroke_color": { "type": "array", "items": { "type": "number" } }, "fill_color": { "type": "array", "items": { "type": "number" } } } })),
        ("rnote_edit_shape", "Edit an existing shape stroke's geometry or style by stroke_id.", json!({ "type": "object", "required": ["stroke_id"], "properties": { "stroke_id": { "type": "integer" }, "shape": shape_schema, "stroke_width": { "type": "number" }, "stroke_color": { "type": "array", "items": { "type": "number" } }, "fill_color": { "type": "array", "items": { "type": "number" } } } })),
        ("rnote_move_strokes", "Move one or more strokes by (dx, dy).", json!({ "type": "object", "required": ["stroke_ids", "dx", "dy"], "properties": { "stroke_ids": { "type": "array", "items": { "type": "integer" } }, "dx": { "type": "number" }, "dy": { "type": "number" } } })),
        ("rnote_delete_strokes", "Delete strokes by their stroke_ids.", json!({ "type": "object", "required": ["stroke_ids"], "properties": { "stroke_ids": { "type": "array", "items": { "type": "integer" } } } })),
        ("rnote_set_background", "Set document background color and pattern (none|lines|grid|dots).", json!({ "type": "object", "properties": { "color": { "type": "array", "items": { "type": "number" } }, "pattern": { "type": "string" }, "pattern_size": { "type": "array", "items": { "type": "number" } } } })),
        ("rnote_add_html_graphic", "Render an HTML/CSS/SVG/JS graphic (supports CSS/JS animations) onto the canvas at (x, y).", json!({ "type": "object", "required": ["html", "x", "y"], "properties": { "html": { "type": "string" }, "css": { "type": "string" }, "js": { "type": "string" }, "x": { "type": "number" }, "y": { "type": "number" }, "width": { "type": "number" }, "height": { "type": "number" }, "animated": { "type": "boolean" }, "fps": { "type": "integer" }, "duration_ms": { "type": "integer" } } })),
        ("rnote_list_html_graphics", "List all editable HTML/SVG artifacts in the document with their stroke_ids and bounds.", json!({ "type": "object", "properties": {} })),
        ("rnote_get_html_graphic", "Get the full HTML/CSS/JS source code and animation settings of an artifact by stroke_id.", json!({ "type": "object", "required": ["stroke_id"], "properties": { "stroke_id": { "type": "integer" } } })),
        ("rnote_update_html_graphic", "Update the HTML/CSS/JS code, size, or animation settings of an existing artifact by stroke_id and re-render it in place.", json!({ "type": "object", "required": ["stroke_id"], "properties": { "stroke_id": { "type": "integer" }, "html": { "type": "string" }, "css": { "type": "string" }, "js": { "type": "string" }, "width": { "type": "number" }, "height": { "type": "number" }, "animated": { "type": "boolean" }, "fps": { "type": "integer" }, "duration_ms": { "type": "integer" } } })),
        ("rnote_list_pages", "List all notebook pages with dimensions, stroke/handwriting/text/artifact/image counts, and text previews. Optional file_path targets a closed .rnote file or matching open tab.", json!({ "type": "object", "properties": { "file_path": { "type": "string" } } })),
        ("rnote_read_page", "Read a single page's full HTML code representation (with numbered lines, embedded handwriting SVGs, text, shapes, images, and HTML artifacts). Works like read_file.", json!({ "type": "object", "required": ["page_index"], "properties": { "page_index": { "type": "integer" }, "start_line": { "type": "integer" }, "end_line": { "type": "integer" }, "include_image_data": { "type": "boolean" }, "file_path": { "type": "string" } } })),
        ("rnote_grep_pages", "Search across all pages' HTML code (text, handwriting, shapes, HTML/CSS/JS artifacts) for a query string. Works like grep_search.", json!({ "type": "object", "required": ["query"], "properties": { "query": { "type": "string" }, "file_path": { "type": "string" } } })),
        ("rnote_edit_page", "Edit a page's HTML code via search-and-replace (target -> replacement) and sync changes live to the open document or .rnote file on disk. Works like edit_file.", json!({ "type": "object", "required": ["page_index", "target", "replacement"], "properties": { "page_index": { "type": "integer" }, "target": { "type": "string" }, "replacement": { "type": "string" }, "file_path": { "type": "string" } } })),
        ("rnote_write_page", "Replace the full HTML of a page and sync changes live to the open document or .rnote file on disk. Works like write_file.", json!({ "type": "object", "required": ["page_index", "html"], "properties": { "page_index": { "type": "integer" }, "html": { "type": "string" }, "file_path": { "type": "string" } } })),
        ("rnote_render_page", "Render a single page (0-based page_index) as PNG for visual inspection (defaults to bitmap_scalefactor=0.5 for speed). Optional file_path targets a closed .rnote file or matching open tab.", json!({ "type": "object", "required": ["page_index"], "properties": { "page_index": { "type": "integer" }, "bitmap_scalefactor": { "type": "number", "default": 0.5 }, "file_path": { "type": "string" } } })),
    ];
    serde_json::Value::Array(
        tools
            .into_iter()
            .map(|(name, description, parameters)| {
                json!({
                    "type": "function",
                    "function": {
                        "name": name,
                        "description": description,
                        "parameters": parameters
                    }
                })
            })
            .collect(),
    )
}

/// Executes a read-only named MCP/AI tool against `&Engine`.
///
/// Returns `None` if `name` is a mutating or unknown tool.
pub fn execute_engine_tool_ref(
    engine: &Engine,
    name: &str,
    args: &serde_json::Value,
) -> Option<anyhow::Result<(serde_json::Value, WidgetFlags)>> {
    let res = match name {
        "rnote_get_document_context" => match serde_json::to_value(inspect_engine(engine)) {
            Ok(v) => Ok((v, WidgetFlags::default())),
            Err(e) => Err(e.into()),
        },
        "rnote_search_text" => {
            let query = match args.get("query").and_then(|v| v.as_str()) {
                Some(q) => q,
                None => return Some(Err(anyhow::anyhow!("Missing 'query'"))),
            };
            let matches: Vec<serde_json::Value> = engine
                .search_text(query)
                .into_iter()
                .map(|(k, b)| {
                    serde_json::json!({
                        "stroke_id": key_to_u64(k),
                        "bounds": [b.mins.x, b.mins.y, b.maxs.x, b.maxs.y]
                    })
                })
                .collect();
            Ok((serde_json::json!({ "matches": matches }), WidgetFlags::default()))
        }
        "rnote_list_html_graphics" => {
            let items: Vec<serde_json::Value> = engine
                .store
                .stroke_keys_as_rendered()
                .into_iter()
                .filter_map(|key| {
                    let stroke = engine.store.get_stroke_ref(key)?;
                    let src = stroke.html_source()?;
                    let b = stroke.bounds();
                    Some(serde_json::json!({
                        "stroke_id": key_to_u64(key),
                        "bounds": [b.mins[0], b.mins[1], b.maxs[0], b.maxs[1]],
                        "animated": src.animated,
                        "fps": src.fps,
                        "duration_ms": src.duration_ms,
                        "html": src.html,
                        "css": src.css,
                        "js": src.js,
                    }))
                })
                .collect();
            Ok((serde_json::json!({ "artifacts": items }), WidgetFlags::default()))
        }
        "rnote_get_html_graphic" => {
            let stroke_id = match args.get("stroke_id").and_then(|v| v.as_u64()) {
                Some(id) => id,
                None => return Some(Err(anyhow::anyhow!("Missing 'stroke_id' parameter"))),
            };
            match prepare_update_html_graphic(
                engine, stroke_id, None, None, None, None, None, None, None, None,
            ) {
                Ok(spec) => Ok((
                    serde_json::json!({
                        "stroke_id": stroke_id,
                        "x": spec.x,
                        "y": spec.y,
                        "width": spec.width,
                        "height": spec.height,
                        "animated": spec.animated.unwrap_or(false),
                        "fps": spec.fps,
                        "duration_ms": spec.duration_ms,
                        "html": spec.html,
                        "css": spec.css,
                        "js": spec.js,
                    }),
                    WidgetFlags::default(),
                )),
                Err(e) => Err(e),
            }
        }
        "rnote_list_pages" => {
            let pages = crate::page_html::list_pages_summary(engine);
            Ok((serde_json::json!({ "pages": pages }), WidgetFlags::default()))
        }
        "rnote_read_page" => {
            let page_index = match args.get("page_index").and_then(|v| v.as_u64()) {
                Some(idx) => idx as usize,
                None => return Some(Err(anyhow::anyhow!("Missing 'page_index' parameter"))),
            };
            let include_image_data = args
                .get("include_image_data")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match crate::page_html::export_page_html(engine, page_index, include_image_data) {
                Ok(html) => {
                    let lines: Vec<&str> = html.lines().collect();
                    let total_lines = lines.len();
                    let start = args
                        .get("start_line")
                        .and_then(|v| v.as_u64())
                        .map(|n| (n.max(1) as usize).saturating_sub(1))
                        .unwrap_or(0)
                        .min(total_lines);
                    let end = args
                        .get("end_line")
                        .and_then(|v| v.as_u64())
                        .map(|n| (n as usize).min(total_lines))
                        .unwrap_or(total_lines)
                        .max(start);
                    let numbered = lines[start..end]
                        .iter()
                        .enumerate()
                        .map(|(i, l)| format!("{}: {l}", start + i + 1))
                        .collect::<Vec<_>>()
                        .join("\n");
                    Ok((
                        serde_json::json!({
                            "page_index": page_index,
                            "total_lines": total_lines,
                            "start_line": start + 1,
                            "end_line": end,
                            "content": numbered,
                        }),
                        WidgetFlags::default(),
                    ))
                }
                Err(e) => Err(e),
            }
        }
        "rnote_grep_pages" => {
            let query = match args.get("query").and_then(|v| v.as_str()) {
                Some(q) => q,
                None => return Some(Err(anyhow::anyhow!("Missing 'query' parameter"))),
            };
            match crate::page_html::grep_pages(engine, query) {
                Ok(matches) => Ok((serde_json::json!({ "matches": matches }), WidgetFlags::default())),
                Err(e) => Err(e),
            }
        }
        _ => return None,
    };
    Some(res)
}

/// Executes a named MCP/AI tool directly against `Engine`.
pub fn execute_engine_tool(
    engine: &mut Engine,
    name: &str,
    args: &serde_json::Value,
) -> anyhow::Result<(serde_json::Value, WidgetFlags)> {
    if let Some(res) = execute_engine_tool_ref(engine, name, args) {
        return res;
    }
    match name {
        "rnote_add_text" => {
            let mut v = args.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("op".to_string(), serde_json::json!("add_text"));
            }
            let mutation: McpMutation = serde_json::from_value(v)?;
            let (res, flags) = apply_mutation(engine, mutation)?;
            Ok((serde_json::to_value(res)?, flags))
        }
        "rnote_update_text" => {
            let mut v = args.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("op".to_string(), serde_json::json!("update_text"));
            }
            let mutation: McpMutation = serde_json::from_value(v)?;
            let (res, flags) = apply_mutation(engine, mutation)?;
            Ok((serde_json::to_value(res)?, flags))
        }
        "rnote_add_shape" => {
            let mut v = args.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("op".to_string(), serde_json::json!("add_shape"));
            }
            let mutation: McpMutation = serde_json::from_value(v)?;
            let (res, flags) = apply_mutation(engine, mutation)?;
            Ok((serde_json::to_value(res)?, flags))
        }
        "rnote_edit_shape" => {
            let mut v = args.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("op".to_string(), serde_json::json!("edit_shape"));
            }
            let mutation: McpMutation = serde_json::from_value(v)?;
            let (res, flags) = apply_mutation(engine, mutation)?;
            Ok((serde_json::to_value(res)?, flags))
        }
        "rnote_move_strokes" => {
            let mut v = args.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("op".to_string(), serde_json::json!("move_strokes"));
            }
            let mutation: McpMutation = serde_json::from_value(v)?;
            let (res, flags) = apply_mutation(engine, mutation)?;
            Ok((serde_json::to_value(res)?, flags))
        }
        "rnote_delete_strokes" => {
            let mut v = args.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("op".to_string(), serde_json::json!("delete_strokes"));
            }
            let mutation: McpMutation = serde_json::from_value(v)?;
            let (res, flags) = apply_mutation(engine, mutation)?;
            Ok((serde_json::to_value(res)?, flags))
        }
        "rnote_set_background" => {
            let mut v = args.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("op".to_string(), serde_json::json!("set_background"));
            }
            let mutation: McpMutation = serde_json::from_value(v)?;
            let (res, flags) = apply_mutation(engine, mutation)?;
            Ok((serde_json::to_value(res)?, flags))
        }
        "rnote_add_html_graphic" => {
            let mut v = args.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("op".to_string(), serde_json::json!("add_html_graphic"));
            }
            let mutation: McpMutation = serde_json::from_value(v)?;
            let (res, flags) = apply_mutation(engine, mutation)?;
            Ok((serde_json::to_value(res)?, flags))
        }
        "rnote_update_html_graphic" => {
            let mut v = args.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("op".to_string(), serde_json::json!("update_html_graphic"));
            }
            let mutation: McpMutation = serde_json::from_value(v)?;
            let (res, flags) = apply_mutation(engine, mutation)?;
            Ok((serde_json::to_value(res)?, flags))
        }
        "rnote_edit_page" => {
            let mut v = args.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("op".to_string(), serde_json::json!("edit_page"));
            }
            let mutation: McpMutation = serde_json::from_value(v)?;
            let (res, flags) = apply_mutation(engine, mutation)?;
            Ok((serde_json::to_value(res)?, flags))
        }
        "rnote_write_page" => {
            let mut v = args.clone();
            if let Some(obj) = v.as_object_mut() {
                obj.insert("op".to_string(), serde_json::json!("write_page"));
            }
            let mutation: McpMutation = serde_json::from_value(v)?;
            let (res, flags) = apply_mutation(engine, mutation)?;
            Ok((serde_json::to_value(res)?, flags))
        }
        other => anyhow::bail!("Unknown engine tool: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strokes::textstroke::{RangedTextAttribute, TextAttribute};

    #[test]
    fn mcp_inspect_and_mutate_roundtrip() {
        let mut engine = Engine::default();

        let (text_res, flags) = apply_mutation(
            &mut engine,
            McpMutation::AddText {
                text: "# Hello\n$x^2 + y^2 = r^2$".to_string(),
                x: 100.0,
                y: 120.0,
                font_size: Some(28.0),
                color: Some([0.1, 0.2, 0.3, 1.0]),
                max_width: None,
                markdown_enabled: Some(true),
            },
        )
        .unwrap();
        assert!(flags.store_modified);
        assert_eq!(text_res.stroke_count, 1);
        let text_id = text_res.affected_stroke_ids[0];

        let (shape_res, _) = apply_mutation(
            &mut engine,
            McpMutation::AddShape {
                shape: McpShapeSpec::Rectangle {
                    x: 80.0,
                    y: 100.0,
                    width: 200.0,
                    height: 120.0,
                    angle_rad: 0.0,
                },
                stroke_width: Some(3.0),
                stroke_color: Some([0.0, 0.0, 0.0, 1.0]),
                fill_color: None,
            },
        )
        .unwrap();
        assert_eq!(shape_res.stroke_count, 2);

        let ctx = inspect_engine(&engine);
        assert_eq!(ctx.stroke_count, 2);
        assert!(matches!(
            &ctx.strokes[0].details,
            McpStrokeDetails::Text { text, .. } if text.contains("Hello")
        ));

        let _ = apply_mutation(
            &mut engine,
            McpMutation::UpdateText {
                stroke_id: text_id,
                text: "Updated note".to_string(),
            },
        )
        .unwrap();
        let ctx2 = inspect_engine(&engine);
        assert!(matches!(
            &ctx2.strokes[0].details,
            McpStrokeDetails::Text { text, .. } if text == "Updated note"
        ));

        let (del_res, _) = apply_mutation(
            &mut engine,
            McpMutation::DeleteStrokes {
                stroke_ids: vec![text_id],
            },
        )
        .unwrap();
        assert_eq!(del_res.stroke_count, 1);

        // Deleted strokes cannot be updated or deleted again.
        assert!(
            apply_mutation(
                &mut engine,
                McpMutation::UpdateText {
                    stroke_id: text_id,
                    text: "Ghost".to_string(),
                },
            )
            .is_err()
        );
        assert!(
            apply_mutation(
                &mut engine,
                McpMutation::DeleteStrokes {
                    stroke_ids: vec![text_id],
                },
            )
            .is_err()
        );
    }

    #[test]
    fn mcp_move_edit_shape_and_search() {
        let mut engine = Engine::default();
        let (t_res, _) = execute_engine_tool(
            &mut engine,
            "rnote_add_text",
            &serde_json::json!({ "text": "Quantum mechanics", "x": 10.0, "y": 20.0 }),
        )
        .unwrap();
        assert_eq!(t_res["stroke_count"], 1);

        let (search_res, _) = execute_engine_tool(
            &mut engine,
            "rnote_search_text",
            &serde_json::json!({ "query": "quantum" }),
        )
        .unwrap();
        assert_eq!(search_res["matches"].as_array().unwrap().len(), 1);

        let (s_res, _) = execute_engine_tool(
            &mut engine,
            "rnote_add_shape",
            &serde_json::json!({
                "shape": { "shape_type": "line", "x1": 0.0, "y1": 0.0, "x2": 50.0, "y2": 0.0 }
            }),
        )
        .unwrap();
        let shape_id = s_res["affected_stroke_ids"][0].as_u64().unwrap();
        let _ = execute_engine_tool(
            &mut engine,
            "rnote_edit_shape",
            &serde_json::json!({
                "stroke_id": shape_id,
                "stroke_width": 6.0,
                "shape": { "shape_type": "arrow", "x1": 0.0, "y1": 0.0, "x2": 100.0, "y2": 50.0 }
            }),
        )
        .unwrap();
        let _ = execute_engine_tool(
            &mut engine,
            "rnote_move_strokes",
            &serde_json::json!({ "stroke_ids": [shape_id], "dx": 15.0, "dy": 25.0 }),
        )
        .unwrap();
        let _ = execute_engine_tool(
            &mut engine,
            "rnote_set_background",
            &serde_json::json!({ "pattern": "grid" }),
        )
        .unwrap();
        assert_eq!(openai_tools_schema().as_array().unwrap().len(), 19);
    }

    #[test]
    fn mcp_page_html_coding_agent_tools_roundtrip() {
        let mut engine = Engine::default();
        let _ = execute_engine_tool(
            &mut engine,
            "rnote_add_text",
            &serde_json::json!({ "text": "Original Note", "x": 100.0, "y": 100.0 }),
        )
        .unwrap();

        let (pages_val, _) =
            execute_engine_tool(&mut engine, "rnote_list_pages", &serde_json::json!({})).unwrap();
        assert!(!pages_val["pages"].as_array().unwrap().is_empty());

        let (grep_val, _) = execute_engine_tool(
            &mut engine,
            "rnote_grep_pages",
            &serde_json::json!({ "query": "Original Note" }),
        )
        .unwrap();
        assert_eq!(grep_val["matches"].as_array().unwrap().len(), 1);
        let page_idx = grep_val["matches"][0]["page_index"].as_u64().unwrap();

        let (read_val, _) = execute_engine_tool(
            &mut engine,
            "rnote_read_page",
            &serde_json::json!({ "page_index": page_idx }),
        )
        .unwrap();
        assert!(read_val["content"].as_str().unwrap().contains("Original Note"));

        let _ = execute_engine_tool(
            &mut engine,
            "rnote_edit_page",
            &serde_json::json!({
                "page_index": page_idx,
                "target": "Original Note",
                "replacement": "Updated Note"
            }),
        )
        .unwrap();

        let (grep_after, _) = execute_engine_tool(
            &mut engine,
            "rnote_grep_pages",
            &serde_json::json!({ "query": "Updated Note" }),
        )
        .unwrap();
        assert_eq!(grep_after["matches"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn mcp_html_artifact_list_get_update_roundtrip() {
        let mut engine = Engine::default();
        let (add_val, _) = execute_engine_tool(
            &mut engine,
            "rnote_add_html_graphic",
            &serde_json::json!({
                "html": "<svg width=\"100\" height=\"50\"><rect width=\"100\" height=\"50\" fill=\"red\"/></svg>",
                "x": 20.0,
                "y": 30.0,
                "width": 100.0,
                "height": 50.0
            }),
        )
        .unwrap();
        let id = add_val["affected_stroke_ids"][0].as_u64().unwrap();

        let (list_val, _) =
            execute_engine_tool(&mut engine, "rnote_list_html_graphics", &serde_json::json!({}))
                .unwrap();
        assert_eq!(list_val["artifacts"].as_array().unwrap().len(), 1);

        let (get_val, _) = execute_engine_tool(
            &mut engine,
            "rnote_get_html_graphic",
            &serde_json::json!({ "stroke_id": id }),
        )
        .unwrap();
        assert!(get_val["html"].as_str().unwrap().contains("red"));

        let (upd_val, _) = execute_engine_tool(
            &mut engine,
            "rnote_update_html_graphic",
            &serde_json::json!({
                "stroke_id": id,
                "html": "<svg width=\"100\" height=\"50\"><rect width=\"100\" height=\"50\" fill=\"blue\"/></svg>"
            }),
        )
        .unwrap();
        let new_id = upd_val["affected_stroke_ids"][0].as_u64().unwrap();
        assert_ne!(new_id, id);

        let (get_new, _) = execute_engine_tool(
            &mut engine,
            "rnote_get_html_graphic",
            &serde_json::json!({ "stroke_id": new_id }),
        )
        .unwrap();
        assert!(get_new["html"].as_str().unwrap().contains("blue"));
    }

    #[test]
    fn mcp_update_text_clears_stale_ranged_attributes() {
        let mut engine = Engine::default();
        let mut style = TextStyle::default();
        style.ranged_text_attributes.push(RangedTextAttribute {
            range: 5..20,
            attribute: TextAttribute::Underline(true),
        });
        let key = engine.store.insert_stroke(
            Stroke::TextStroke(TextStroke::new(
                "01234567890123456789".to_string(),
                Vector2::new(10.0, 10.0),
                style,
            )),
            Some(StrokeLayer::UserLayer(0)),
        );
        let id = key_to_u64(key);

        let (_, flags) = apply_mutation(
            &mut engine,
            McpMutation::UpdateText {
                stroke_id: id,
                text: "Hi".to_string(),
            },
        )
        .unwrap();
        assert!(flags.store_modified);

        let Stroke::TextStroke(ts) = engine.store.get_stroke_ref(key).unwrap() else {
            panic!("expected TextStroke");
        };
        assert!(ts.text_style.ranged_text_attributes.is_empty());
        // Building a text layout must not panic with out-of-bounds range.
        assert!(
            ts.text_style
                .build_text_layout(&mut piet_cairo::CairoText::new(), ts.text.clone())
                .is_ok()
        );
    }

    #[test]
    fn mcp_schema_shape_properties_match_deserializer() {
        let tools = openai_tools_schema();
        let add_shape = tools
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["function"]["name"] == "rnote_add_shape")
            .unwrap();
        let shape_props = &add_shape["function"]["parameters"]["properties"]["shape"]["properties"];
        assert!(shape_props.get("x").is_some());
        assert!(shape_props.get("width").is_some());
        assert!(shape_props.get("cx").is_some());
        assert!(shape_props.get("x1").is_some());
    }

    #[test]
    fn page_html_sync_updates_text_attributes_and_rejects_unclosed_div() {
        let mut engine = Engine::default();
        let (t_res, _) = execute_engine_tool(
            &mut engine,
            "rnote_add_text",
            &serde_json::json!({ "text": "CustomHeading", "x": 50.0, "y": 60.0, "font_size": 20.0 }),
        )
        .unwrap();
        let tid = t_res["affected_stroke_ids"][0].as_u64().unwrap();
        let grep = crate::page_html::grep_pages(&engine, "CustomHeading").unwrap();
        let page_idx = grep[0].page_index;

        let html = crate::page_html::export_page_html(&engine, page_idx, false).unwrap();
        // Change font size and x position in the exported HTML
        let edited = html
            .replace("data-font-size=\"20.00\"", "data-font-size=\"36.00\"")
            .replace("data-x=\"50.00\"", "data-x=\"150.00\"");
        let _ = crate::page_html::sync_page_html(&mut engine, page_idx, &edited).unwrap();

        let key = u64_to_key(tid);
        let Stroke::TextStroke(ts) = engine.store.get_stroke_ref(key).unwrap() else {
            panic!("expected TextStroke");
        };
        assert!((ts.text_style.font_size - 36.0).abs() < 0.01);
        assert!((ts.affine.translation[0] - 150.0).abs() < 0.01);

        // Unclosed <div data-rnote-type="text"> must fail rather than deleting the stroke.
        let broken = format!("<div data-rnote-type=\"text\" data-stroke-id=\"{tid}\">CustomHeading");
        assert!(crate::page_html::sync_page_html(&mut engine, page_idx, &broken).is_err());
        assert_eq!(engine.store.trashed(key), Some(false));
    }

    #[test]
    fn page_html_sync_handles_unbalanced_div_inside_artifact_template() {
        let mut engine = Engine::default();
        let _ = execute_engine_tool(
            &mut engine,
            "rnote_add_html_graphic",
            &serde_json::json!({
                "html": "<svg width=\"80\" height=\"40\"><rect width=\"80\" height=\"40\" fill=\"green\"/></svg>",
                "x": 20.0,
                "y": 20.0,
                "width": 80.0,
                "height": 40.0
            }),
        )
        .unwrap();
        let _ = execute_engine_tool(
            &mut engine,
            "rnote_add_text",
            &serde_json::json!({ "text": "Keep me", "x": 20.0, "y": 100.0 }),
        )
        .unwrap();

        let grep = crate::page_html::grep_pages(&engine, "Keep me").unwrap();
        let page_idx = grep[0].page_index;
        let html = crate::page_html::export_page_html(&engine, page_idx, false).unwrap();
        // Inject an unbalanced <div> inside <template data-css> (comment/string) and ensure Keep me is not lost.
        let edited = html.replace(
            "<template data-html>",
            "<template data-css>/* <div> */</template><template data-html>",
        );
        let plan = crate::page_html::prepare_page_html_sync(&engine, page_idx, &edited).unwrap();
        assert!(plan.removed_stroke_ids.is_empty());
    }
}
