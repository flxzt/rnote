//! Per-page HTML code representation, grep/read/edit helpers, and live document sync.

use crate::Engine;
use crate::WidgetFlags;
use crate::html_render::{HtmlArtifactSource, render_html_artifact};
use crate::mcp::{McpMutation, McpMutationResult, apply_mutation, stroke_key_to_u64};
use crate::store::StrokeKey;
use crate::store::chrono_comp::StrokeLayer;
use crate::strokes::{Content, Stroke};
use base64::Engine as _;
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use rnote_compose::shapes::Shapeable;
use rnote_compose::splitorder::SplitOrder;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageSummary {
    pub page_index: usize,
    pub page_number: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub stroke_count: usize,
    pub text_count: usize,
    pub handwriting_count: usize,
    pub shape_count: usize,
    pub artifact_count: usize,
    pub image_count: usize,
    pub preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageGrepMatch {
    pub page_index: usize,
    pub page_number: usize,
    pub line_number: usize,
    pub line: String,
}

/// Returns the bounding boxes of all pages in the document in row-major order.
pub fn page_bounds_list(engine: &Engine) -> Vec<Aabb> {
    let mut pages = engine.document.pages_bounds(SplitOrder::RowMajor);
    if pages.is_empty() {
        pages.push(engine.document.bounds());
    }
    pages
}

/// Maps a stroke's bounding box to its owning page index.
pub fn page_index_for_stroke(bounds: Aabb, pages: &[Aabb]) -> usize {
    if pages.is_empty() {
        return 0;
    }
    let center = bounds.center();
    if let Some((idx, _)) = pages
        .iter()
        .enumerate()
        .find(|(_, page)| page.contains_local_point(center.into()))
    {
        return idx;
    }
    // Fallback to nearest page center
    pages
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let da = (a.center() - center).length_squared();
            let db = (b.center() - center).length_squared();
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i)
        .unwrap_or(0)
}

fn strokes_on_page(engine: &Engine, page_index: usize, pages: &[Aabb]) -> Vec<StrokeKey> {
    engine
        .store
        .stroke_keys_as_rendered()
        .into_iter()
        .filter(|&key| {
            engine
                .store
                .get_stroke_ref(key)
                .is_some_and(|s| page_index_for_stroke(s.bounds(), pages) == page_index)
        })
        .collect()
}

fn color_to_hex(c: rnote_compose::Color) -> String {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    let a = (c.a.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
}

fn parse_hex_color(s: &str) -> Option<[f64; 4]> {
    let hex = s.trim().strip_prefix('#')?;
    if hex.len() == 6 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f64 / 255.0;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f64 / 255.0;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f64 / 255.0;
        Some([r, g, b, 1.0])
    } else if hex.len() == 8 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f64 / 255.0;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f64 / 255.0;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f64 / 255.0;
        let a = u8::from_str_radix(&hex[6..8], 16).ok()? as f64 / 255.0;
        Some([r, g, b, a])
    } else {
        None
    }
}

fn escape_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn unescape_attr(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn unescape_text(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Summarizes every page in the document.
pub fn list_pages_summary(engine: &Engine) -> Vec<PageSummary> {
    let pages = page_bounds_list(engine);
    let mut summaries = Vec::with_capacity(pages.len());
    for (idx, page) in pages.iter().enumerate() {
        let keys = strokes_on_page(engine, idx, &pages);
        let mut text_count = 0usize;
        let mut handwriting_count = 0usize;
        let mut shape_count = 0usize;
        let mut artifact_count = 0usize;
        let mut image_count = 0usize;
        let mut preview_parts = Vec::new();
        for key in &keys {
            let Some(stroke) = engine.store.get_stroke_ref(*key) else {
                continue;
            };
            if stroke.html_source().is_some() {
                artifact_count += 1;
            }
            match stroke {
                Stroke::TextStroke(ts) => {
                    text_count += 1;
                    let first_line = ts.text.lines().next().unwrap_or("").trim();
                    if !first_line.is_empty() && preview_parts.len() < 3 {
                        preview_parts.push(first_line.chars().take(60).collect::<String>());
                    }
                }
                Stroke::BrushStroke(_) => handwriting_count += 1,
                Stroke::ShapeStroke(_) => shape_count += 1,
                Stroke::BitmapImage(bi) => {
                    if bi.html_source.is_none() {
                        image_count += 1;
                    }
                }
                Stroke::VectorImage(vi) => {
                    if vi.html_source.is_none() {
                        image_count += 1;
                    }
                }
            }
        }
        summaries.push(PageSummary {
            page_index: idx,
            page_number: idx + 1,
            x: page.mins[0],
            y: page.mins[1],
            width: page.extents()[0],
            height: page.extents()[1],
            stroke_count: keys.len(),
            text_count,
            handwriting_count,
            shape_count,
            artifact_count,
            image_count,
            preview: preview_parts.join(" | "),
        });
    }
    summaries
}

/// Exports a single page (`page_index`, 0-based) as structured, editable HTML.
pub fn export_page_html(
    engine: &Engine,
    page_index: usize,
    include_image_data: bool,
) -> anyhow::Result<String> {
    let pages = page_bounds_list(engine);
    let page = pages
        .get(page_index)
        .ok_or_else(|| anyhow::anyhow!("page_index {page_index} out of bounds (0..{})", pages.len()))?;
    let keys = strokes_on_page(engine, page_index, &pages);

    let bg_hex = color_to_hex(engine.document.config.background.color);
    let pattern = format!("{:?}", engine.document.config.background.pattern).to_lowercase();
    let px = page.mins[0];
    let py = page.mins[1];
    let pw = page.extents()[0];
    let ph = page.extents()[1];

    let mut out = String::new();
    let _ = writeln!(out, "<!DOCTYPE html>");
    let _ = writeln!(out, "<html lang=\"en\">");
    let _ = writeln!(out, "<head>");
    let _ = writeln!(out, "  <meta charset=\"utf-8\" />");
    let _ = writeln!(
        out,
        "  <meta name=\"rnote-page\" data-page-index=\"{page_index}\" data-x=\"{px:.2}\" data-y=\"{py:.2}\" data-width=\"{pw:.2}\" data-height=\"{ph:.2}\" data-bg-color=\"{bg_hex}\" data-pattern=\"{pattern}\" />"
    );
    let _ = writeln!(out, "  <title>Page {}</title>", page_index + 1);
    let _ = writeln!(out, "</head>");
    let _ = writeln!(
        out,
        "<body style=\"position:relative;width:{pw:.0}px;height:{ph:.0}px;background:{bg_hex};\">"
    );

    for key in keys {
        let Some(stroke) = engine.store.get_stroke_ref(key) else {
            continue;
        };
        let sid = stroke_key_to_u64(key);
        let b = stroke.bounds();
        let x = b.mins[0];
        let y = b.mins[1];
        let w = b.extents()[0];
        let h = b.extents()[1];

        if let Some(src) = stroke.html_source() {
            let _ = writeln!(
                out,
                "  <div data-rnote-type=\"html-artifact\" data-stroke-id=\"{sid}\" data-x=\"{x:.2}\" data-y=\"{y:.2}\" data-w=\"{:.2}\" data-h=\"{:.2}\" data-animated=\"{}\" data-fps=\"{}\" data-duration-ms=\"{}\">",
                src.width, src.height, src.animated, src.fps, src.duration_ms
            );
            let _ = writeln!(out, "    <template data-html>{}</template>", src.html);
            if !src.css.is_empty() {
                let _ = writeln!(out, "    <template data-css>{}</template>", src.css);
            }
            if !src.js.is_empty() {
                let _ = writeln!(out, "    <template data-js>{}</template>", src.js);
            }
            let _ = writeln!(out, "  </div>");
            continue;
        }

        match stroke {
            Stroke::TextStroke(ts) => {
                let pos = ts.affine.translation;
                let color = color_to_hex(ts.text_style.color);
                let max_w = ts
                    .text_style
                    .max_width()
                    .map(|mw| format!(" data-max-width=\"{mw:.2}\""))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "  <div data-rnote-type=\"text\" data-stroke-id=\"{sid}\" data-x=\"{:.2}\" data-y=\"{:.2}\" data-font-size=\"{:.2}\" data-color=\"{color}\"{max_w} data-markdown=\"{}\">{}</div>",
                    pos[0],
                    pos[1],
                    ts.text_style.font_size,
                    ts.text_style.markdown_enabled,
                    escape_text(&ts.text)
                );
            }
            Stroke::ShapeStroke(ss) => {
                let shape_json = serde_json::to_string(&ss.shape).unwrap_or_default();
                let sw = ss.style.stroke_width();
                let sc = ss
                    .style
                    .stroke_color()
                    .map(color_to_hex)
                    .unwrap_or_else(|| "#000000ff".to_string());
                let fc = ss
                    .style
                    .fill_color()
                    .map(|c| format!(" data-fill-color=\"{}\"", color_to_hex(c)))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "  <div data-rnote-type=\"shape\" data-stroke-id=\"{sid}\" data-x=\"{x:.2}\" data-y=\"{y:.2}\" data-w=\"{w:.2}\" data-h=\"{h:.2}\" data-stroke-width=\"{sw:.2}\" data-stroke-color=\"{sc}\"{fc} data-shape=\"{}\"></div>",
                    escape_attr(&shape_json)
                );
            }
            Stroke::BrushStroke(_) => {
                let svg_inner = stroke
                    .gen_svg()
                    .ok()
                    .map(|s| s.svg_data)
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "  <svg data-rnote-type=\"handwriting\" data-stroke-id=\"{sid}\" data-x=\"{x:.2}\" data-y=\"{y:.2}\" data-w=\"{w:.2}\" data-h=\"{h:.2}\" viewBox=\"{x:.2} {y:.2} {w:.2} {h:.2}\">{svg_inner}</svg>"
                );
            }
            Stroke::VectorImage(vi) => {
                let _ = writeln!(
                    out,
                    "  <div data-rnote-type=\"vector\" data-stroke-id=\"{sid}\" data-x=\"{x:.2}\" data-y=\"{y:.2}\" data-w=\"{w:.2}\" data-h=\"{h:.2}\">{}</div>",
                    vi.svg_data
                );
            }
            Stroke::BitmapImage(bi) => {
                let src_attr = if include_image_data {
                    match bi
                        .image
                        .clone()
                        .into_encoded_bytes(image::ImageFormat::Png, None)
                    {
                        Ok(bytes) => format!(
                            "data:image/png;base64,{}",
                            base64::engine::general_purpose::STANDARD.encode(bytes)
                        ),
                        Err(_) => format!("rnote-embedded://bitmap/{sid}.png"),
                    }
                } else {
                    format!("rnote-embedded://bitmap/{sid}.png")
                };
                let _ = writeln!(
                    out,
                    "  <img data-rnote-type=\"bitmap\" data-stroke-id=\"{sid}\" data-x=\"{x:.2}\" data-y=\"{y:.2}\" data-w=\"{w:.2}\" data-h=\"{h:.2}\" data-pixel-w=\"{}\" data-pixel-h=\"{}\" src=\"{src_attr}\" />",
                    bi.image.pixel_width, bi.image.pixel_height
                );
            }
        }
    }

    let _ = writeln!(out, "</body>");
    let _ = writeln!(out, "</html>");
    Ok(out)
}

/// Searches across all pages' HTML representations (case-insensitive substring).
pub fn grep_pages(engine: &Engine, query: &str) -> anyhow::Result<Vec<PageGrepMatch>> {
    if query.is_empty() {
        anyhow::bail!("grep query must not be empty");
    }
    let q_lower = query.to_lowercase();
    let pages = page_bounds_list(engine);
    let mut matches = Vec::new();
    for page_index in 0..pages.len() {
        let html = export_page_html(engine, page_index, false)?;
        for (i, line) in html.lines().enumerate() {
            if line.to_lowercase().contains(&q_lower) {
                matches.push(PageGrepMatch {
                    page_index,
                    page_number: page_index + 1,
                    line_number: i + 1,
                    line: line.chars().take(240).collect(),
                });
            }
        }
    }
    Ok(matches)
}

/// Writes `page_001.html`, `page_002.html`, ... into `dir`.
pub fn sync_pages_to_disk(
    engine: &Engine,
    dir: &Path,
    include_image_data: bool,
) -> anyhow::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let pages = page_bounds_list(engine);
    let mut written = Vec::with_capacity(pages.len());
    for idx in 0..pages.len() {
        let html = export_page_html(engine, idx, include_image_data)?;
        let path = dir.join(format!("page_{:03}.html", idx + 1));
        std::fs::write(&path, html)?;
        written.push(path);
    }
    Ok(written)
}

#[derive(Debug, Clone)]
enum ParsedElement {
    Preserve {
        stroke_id: u64,
    },
    Text {
        stroke_id: Option<u64>,
        x: f64,
        y: f64,
        font_size: f64,
        color: [f64; 4],
        max_width: Option<f64>,
        markdown: bool,
        text: String,
    },
    HtmlArtifact {
        stroke_id: Option<u64>,
        x: f64,
        y: f64,
        source: HtmlArtifactSource,
    },
}

/// Pre-computed page sync plan separating background HTML rendering from fast engine mutation.
#[derive(Debug, Clone)]
pub struct PageSyncPlan {
    pub page_index: usize,
    pub removed_stroke_ids: Vec<u64>,
    pub text_updates: Vec<(u64, String)>,
    pub text_adds: Vec<McpMutation>,
    pub artifact_renders: Vec<(Option<u64>, f64, f64, HtmlArtifactSource)>,
}

fn extract_attr(attrs: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = attrs.find(&needle)? + needle.len();
    let end = attrs[start..].find('"')?;
    Some(unescape_attr(&attrs[start..start + end]))
}

fn extract_template(inner: &str, attr_name: &str) -> String {
    let needle = format!("<template {attr_name}>");
    let Some(start) = inner.find(&needle) else {
        return String::new();
    };
    let rest = &inner[start + needle.len()..];
    let Some(end) = rest.find("</template>") else {
        return String::new();
    };
    rest[..end].to_string()
}

fn find_matching_close_div(s: &str, open_end: usize) -> Option<(usize, usize)> {
    let mut depth = 1usize;
    let mut pos = open_end;
    while pos < s.len() {
        let next_open = s[pos..].find("<div").map(|i| pos + i);
        let next_close = s[pos..].find("</div>").map(|i| pos + i);
        match (next_open, next_close) {
            (Some(o), Some(c)) if o < c => {
                depth += 1;
                pos = o + 4;
            }
            (_, Some(c)) => {
                depth -= 1;
                if depth == 0 {
                    return Some((c, c + "</div>".len()));
                }
                pos = c + "</div>".len();
            }
            _ => return None,
        }
    }
    None
}

fn parse_page_elements(html: &str, page_origin: Vector2) -> Vec<ParsedElement> {
    let mut elements = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = html[pos..].find("data-rnote-type=\"") {
        let attr_pos = pos + rel;
        let Some(tag_start) = html[..attr_pos].rfind('<') else {
            pos = attr_pos + 17;
            continue;
        };
        let Some(tag_end_rel) = html[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + tag_end_rel + 1;
        let tag_header = &html[tag_start..tag_end];
        let kind = extract_attr(tag_header, "data-rnote-type").unwrap_or_default();
        let stroke_id = extract_attr(tag_header, "data-stroke-id").and_then(|s| s.parse::<u64>().ok());

        if tag_header.starts_with("<div") {
            let Some((inner_end, full_end)) = find_matching_close_div(html, tag_end) else {
                pos = tag_end;
                continue;
            };
            let inner = &html[tag_end..inner_end];
            match kind.as_str() {
                "text" => {
                    let x = extract_attr(tag_header, "data-x")
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(page_origin[0] + 60.0);
                    let y = extract_attr(tag_header, "data-y")
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(page_origin[1] + 60.0);
                    let font_size = extract_attr(tag_header, "data-font-size")
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(20.0);
                    let color = extract_attr(tag_header, "data-color")
                        .and_then(|s| parse_hex_color(&s))
                        .unwrap_or([0.1, 0.1, 0.1, 1.0]);
                    let max_width =
                        extract_attr(tag_header, "data-max-width").and_then(|s| s.parse::<f64>().ok());
                    let markdown = extract_attr(tag_header, "data-markdown")
                        .map(|s| s != "false")
                        .unwrap_or(true);
                    elements.push(ParsedElement::Text {
                        stroke_id,
                        x,
                        y,
                        font_size,
                        color,
                        max_width,
                        markdown,
                        text: unescape_text(inner),
                    });
                }
                "html-artifact" => {
                    let x = extract_attr(tag_header, "data-x")
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(page_origin[0] + 60.0);
                    let y = extract_attr(tag_header, "data-y")
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(page_origin[1] + 60.0);
                    let width = extract_attr(tag_header, "data-w")
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(400.0);
                    let height = extract_attr(tag_header, "data-h")
                        .and_then(|s| s.parse::<f64>().ok())
                        .unwrap_or(300.0);
                    let animated = extract_attr(tag_header, "data-animated")
                        .map(|s| s == "true")
                        .unwrap_or(false);
                    let fps = extract_attr(tag_header, "data-fps")
                        .and_then(|s| s.parse::<u8>().ok())
                        .unwrap_or(15);
                    let duration_ms = extract_attr(tag_header, "data-duration-ms")
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(3000);
                    let tpl_html = extract_template(inner, "data-html");
                    let tpl_css = extract_template(inner, "data-css");
                    let tpl_js = extract_template(inner, "data-js");
                    let html_body = if tpl_html.is_empty() && tpl_css.is_empty() && tpl_js.is_empty() {
                        inner.trim().to_string()
                    } else {
                        tpl_html
                    };
                    elements.push(ParsedElement::HtmlArtifact {
                        stroke_id,
                        x,
                        y,
                        source: HtmlArtifactSource {
                            html: html_body,
                            css: tpl_css,
                            js: tpl_js,
                            width,
                            height,
                            animated,
                            fps,
                            duration_ms,
                        },
                    });
                }
                _ => {
                    if let Some(id) = stroke_id {
                        elements.push(ParsedElement::Preserve { stroke_id: id });
                    }
                }
            }
            pos = full_end;
        } else {
            if let Some(id) = stroke_id {
                elements.push(ParsedElement::Preserve { stroke_id: id });
            }
            pos = tag_end;
        }
    }
    elements
}

/// Computes the diff between `new_html` and the existing strokes on `page_index`.
pub fn prepare_page_html_sync(
    engine: &Engine,
    page_index: usize,
    new_html: &str,
) -> anyhow::Result<PageSyncPlan> {
    let pages = page_bounds_list(engine);
    let page = pages
        .get(page_index)
        .ok_or_else(|| anyhow::anyhow!("page_index {page_index} out of bounds (0..{})", pages.len()))?;
    let existing_keys = strokes_on_page(engine, page_index, &pages);
    let existing_ids: HashSet<u64> = existing_keys.iter().map(|&k| stroke_key_to_u64(k)).collect();

    let parsed = parse_page_elements(new_html, page.mins);
    let mut kept_ids = HashSet::new();
    let mut text_updates = Vec::new();
    let mut text_adds = Vec::new();
    let mut artifact_renders = Vec::new();

    for elem in parsed {
        match elem {
            ParsedElement::Preserve { stroke_id } => {
                if existing_ids.contains(&stroke_id) {
                    kept_ids.insert(stroke_id);
                }
            }
            ParsedElement::Text {
                stroke_id,
                x,
                y,
                font_size,
                color,
                max_width,
                markdown,
                text,
            } => {
                if let Some(id) = stroke_id
                    && existing_ids.contains(&id)
                {
                    kept_ids.insert(id);
                    let key = existing_keys
                        .iter()
                        .copied()
                        .find(|&k| stroke_key_to_u64(k) == id);
                    let changed = key
                        .and_then(|k| engine.store.get_stroke_ref(k))
                        .is_some_and(|s| match s {
                            Stroke::TextStroke(ts) => ts.text != text,
                            _ => false,
                        });
                    if changed {
                        text_updates.push((id, text));
                    }
                } else {
                    text_adds.push(McpMutation::AddText {
                        text,
                        x,
                        y,
                        font_size: Some(font_size),
                        color: Some(color),
                        max_width,
                        markdown_enabled: Some(markdown),
                    });
                }
            }
            ParsedElement::HtmlArtifact {
                stroke_id,
                x,
                y,
                source,
            } => {
                if let Some(id) = stroke_id
                    && existing_ids.contains(&id)
                {
                    kept_ids.insert(id);
                    let key = existing_keys
                        .iter()
                        .copied()
                        .find(|&k| stroke_key_to_u64(k) == id);
                    let changed = key
                        .and_then(|k| engine.store.get_stroke_ref(k))
                        .and_then(|s| s.html_source())
                        .is_some_and(|old| old != &source);
                    if changed {
                        artifact_renders.push((Some(id), x, y, source));
                    }
                } else if !source.html.trim().is_empty() {
                    artifact_renders.push((None, x, y, source));
                }
            }
        }
    }

    let removed_stroke_ids = existing_ids
        .into_iter()
        .filter(|id| !kept_ids.contains(id))
        .collect();

    Ok(PageSyncPlan {
        page_index,
        removed_stroke_ids,
        text_updates,
        text_adds,
        artifact_renders,
    })
}

/// Renders all pending HTML artifacts in `plan` (safe to run inside `blocking::unblock`).
pub fn render_plan_artifacts(plan: &PageSyncPlan) -> anyhow::Result<Vec<(Option<u64>, Stroke)>> {
    let mut out = Vec::with_capacity(plan.artifact_renders.len());
    for (old_id, x, y, src) in &plan.artifact_renders {
        let stroke = render_html_artifact(
            &src.html,
            &src.css,
            &src.js,
            Vector2::new(*x, *y),
            src.width,
            src.height,
            Some(src.animated),
            src.fps,
            src.duration_ms,
        )?;
        out.push((*old_id, stroke));
    }
    Ok(out)
}

/// Applies a prepared `PageSyncPlan` and its rendered artifacts to `engine`.
pub fn commit_page_html_sync(
    engine: &mut Engine,
    plan: PageSyncPlan,
    rendered_artifacts: Vec<(Option<u64>, Stroke)>,
) -> anyhow::Result<(McpMutationResult, WidgetFlags)> {
    let mut widget_flags = WidgetFlags::default();
    let mut affected = Vec::new();

    if !plan.removed_stroke_ids.is_empty() {
        let (_, flags) = apply_mutation(
            engine,
            McpMutation::DeleteStrokes {
                stroke_ids: plan.removed_stroke_ids,
            },
        )?;
        widget_flags |= flags;
    }

    for (stroke_id, text) in plan.text_updates {
        let (res, flags) = apply_mutation(
            engine,
            McpMutation::UpdateText { stroke_id, text },
        )?;
        affected.extend(res.affected_stroke_ids);
        widget_flags |= flags;
    }

    for add_mut in plan.text_adds {
        let (res, flags) = apply_mutation(engine, add_mut)?;
        affected.extend(res.affected_stroke_ids);
        widget_flags |= flags;
    }

    for (old_id, stroke) in rendered_artifacts {
        if let Some(old_id) = old_id {
            let (res, flags) = crate::mcp::replace_rendered_stroke(engine, old_id, stroke)?;
            affected.extend(res.affected_stroke_ids);
            widget_flags |= flags;
        } else {
            let key = engine
                .store
                .insert_stroke(stroke, Some(StrokeLayer::Image));
            engine.store.regenerate_rendering_for_stroke_threaded(
                engine.engine_tasks_tx(),
                key,
                engine.camera.viewport(),
                engine.camera.image_scale(),
            );
            affected.push(stroke_key_to_u64(key));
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

/// Synchronous convenience wrapper for CLI / tests.
pub fn sync_page_html(
    engine: &mut Engine,
    page_index: usize,
    new_html: &str,
) -> anyhow::Result<(McpMutationResult, WidgetFlags)> {
    let plan = prepare_page_html_sync(engine, page_index, new_html)?;
    let rendered = render_plan_artifacts(&plan)?;
    commit_page_html_sync(engine, plan, rendered)
}
