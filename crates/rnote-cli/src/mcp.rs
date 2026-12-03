//! Model Context Protocol (MCP) stdio server for Rnote (`rnote-cli mcp`).
//!
//! Speaks JSON-RPC 2.0 over stdin/stdout so AI models/clients (Claude Desktop,
//! Cursor, etc.) can inspect and modify:
//! - Live open Rnote canvas tabs via local Unix socket IPC to `rnote-ui`
//! - Closed `.rnote` files directly on disk via `rnote-engine`

use base64::Engine as _;
use rnote_engine::Engine;
use rnote_engine::engine::EngineSnapshot;
use rnote_engine::engine::export::{DocPagesExportFormat, DocPagesExportPrefs};
use rnote_engine::mcp::{
    McpIpcRequest, McpIpcResponse, McpMutation, McpShapeSpec, apply_mutation,
    default_ipc_socket_path, inspect_engine,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    #[serde(default)]
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i64,
    message: String,
}

impl JsonRpcResponse {
    fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: Some(result),
            error: None,
        }
    }

    fn err(id: Value, code: i64, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(JsonRpcError {
                code,
                message: message.into(),
            }),
        }
    }
}

pub(crate) async fn run_mcp_stdio() -> anyhow::Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    let mut line = String::new();

    while reader.read_line(&mut line)? > 0 {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            if let Some(resp) = handle_jsonrpc_line(trimmed).await {
                let encoded = serde_json::to_string(&resp)?;
                writeln!(writer, "{encoded}")?;
                writer.flush()?;
            }
        }
        line.clear();
    }

    Ok(())
}

async fn handle_jsonrpc_line(line: &str) -> Option<JsonRpcResponse> {
    let req: JsonRpcRequest = match serde_json::from_str(line) {
        Ok(r) => r,
        Err(e) => {
            return Some(JsonRpcResponse::err(
                Value::Null,
                -32700,
                format!("Parse error: {e}"),
            ));
        }
    };

    // Notifications (no `id`) do not receive a response in JSON-RPC 2.0.
    let id = req.id?;

    let resp = match req.method.as_str() {
        "initialize" => JsonRpcResponse::ok(
            id,
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "rnote-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        ),
        "ping" => JsonRpcResponse::ok(id, json!({})),
        "tools/list" => JsonRpcResponse::ok(id, json!({ "tools": tools_schema() })),
        "tools/call" => {
            let name = req.params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = req.params.get("arguments").cloned().unwrap_or(json!({}));
            match call_tool(name, args).await {
                Ok(content) => JsonRpcResponse::ok(
                    id,
                    json!({
                        "content": content,
                        "isError": false
                    }),
                ),
                Err(e) => JsonRpcResponse::ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": format!("Error: {e:#}") }],
                        "isError": true
                    }),
                ),
            }
        }
        other => JsonRpcResponse::err(id, -32601, format!("Method not found: {other}")),
    };

    Some(resp)
}

fn tools_schema() -> Value {
    json!([
        {
            "name": "rnote_list_open_tabs",
            "description": "List all currently open document tabs in the running Rnote GUI (title, file path, active status, unsaved state, stroke count).",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "rnote_get_document_context",
            "description": "Read the full structured context of an Rnote document (document size, camera viewport, all text/Markdown/LaTeX blocks, shapes, brush strokes, and images with IDs and bounding boxes). Works on either an open GUI tab or a closed .rnote file on disk.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_path": {
                        "type": "string",
                        "description": "Path to a closed .rnote file on disk. Omit to inspect an open tab in the running Rnote GUI."
                    },
                    "tab_index": {
                        "type": "integer",
                        "description": "Open tab index (from rnote_list_open_tabs). Defaults to the active tab when file_path is omitted."
                    }
                }
            }
        },
        {
            "name": "rnote_render_preview",
            "description": "Render an Rnote document (open tab or closed .rnote file) to PNG image(s) so multimodal AI models can visually inspect handwritten notes and diagrams.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_path": {
                        "type": "string",
                        "description": "Path to a closed .rnote file on disk. Omit to render an open tab in the running Rnote GUI."
                    },
                    "tab_index": {
                        "type": "integer",
                        "description": "Open tab index. Defaults to the active tab when file_path is omitted."
                    },
                    "scale": {
                        "type": "number",
                        "description": "Bitmap scale factor (0.25 to 3.0, default 1.0)."
                    }
                }
            }
        },
        {
            "name": "rnote_add_text",
            "description": "Add a text, Markdown, or LaTeX block at (x, y) on an open Rnote canvas tab (live update) or in a closed .rnote file.",
            "inputSchema": {
                "type": "object",
                "required": ["text", "x", "y"],
                "properties": {
                    "file_path": { "type": "string", "description": "Optional path to a closed .rnote file. Omit to edit the open GUI tab live." },
                    "tab_index": { "type": "integer" },
                    "text": { "type": "string", "description": "Text content (supports Markdown and $...$ / $$...$$ LaTeX when markdown_enabled is true)." },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "font_size": { "type": "number" },
                    "color": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4, "description": "RGBA [r, g, b, a] in 0.0..1.0" },
                    "max_width": { "type": "number" },
                    "markdown_enabled": { "type": "boolean", "default": true }
                }
            }
        },
        {
            "name": "rnote_add_shape",
            "description": "Add a geometric shape (line, arrow, rectangle, ellipse, polygon) to an open Rnote canvas tab (live update) or a closed .rnote file.",
            "inputSchema": {
                "type": "object",
                "required": ["shape"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "shape": {
                        "type": "object",
                        "description": "Shape spec with 'shape_type': 'line' ({x1,y1,x2,y2}), 'arrow' ({x1,y1,x2,y2}), 'rectangle' ({x,y,width,height,angle_rad?}), 'ellipse' ({cx,cy,rx,ry,angle_rad?}), or 'polygon' ({points: [[x,y], ...]})."
                    },
                    "stroke_width": { "type": "number" },
                    "stroke_color": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 },
                    "fill_color": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 }
                }
            }
        },
        {
            "name": "rnote_update_text",
            "description": "Update the text/Markdown/LaTeX of an existing text stroke by stroke_id on an open tab or closed .rnote file.",
            "inputSchema": {
                "type": "object",
                "required": ["stroke_id", "text"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "stroke_id": { "type": "integer" },
                    "text": { "type": "string" }
                }
            }
        },
        {
            "name": "rnote_delete_strokes",
            "description": "Delete strokes by their stroke_ids on an open tab or closed .rnote file.",
            "inputSchema": {
                "type": "object",
                "required": ["stroke_ids"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "stroke_ids": { "type": "array", "items": { "type": "integer" } }
                }
            }
        },
        {
            "name": "rnote_add_html_graphic",
            "description": "Render an HTML + CSS + JavaScript graphic (e.g. inline SVG diagram, Canvas2D chart, styled card) onto an open Rnote canvas tab or a closed .rnote file.",
            "inputSchema": {
                "type": "object",
                "required": ["html", "x", "y"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "html": { "type": "string", "description": "HTML or inline <svg> markup." },
                    "css": { "type": "string", "description": "Optional CSS styles." },
                    "js": { "type": "string", "description": "Optional JavaScript (executed via headless Chromium when available)." },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "width": { "type": "number", "default": 480 },
                    "height": { "type": "number", "default": 320 }
                }
            }
        },
        {
            "name": "rnote_move_strokes",
            "description": "Move one or more strokes by (dx, dy) on an open tab or closed .rnote file.",
            "inputSchema": {
                "type": "object",
                "required": ["stroke_ids", "dx", "dy"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "stroke_ids": { "type": "array", "items": { "type": "integer" } },
                    "dx": { "type": "number" },
                    "dy": { "type": "number" }
                }
            }
        },
        {
            "name": "rnote_edit_shape",
            "description": "Edit an existing shape stroke's geometry or style by stroke_id.",
            "inputSchema": {
                "type": "object",
                "required": ["stroke_id"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "stroke_id": { "type": "integer" },
                    "shape": { "type": "object" },
                    "stroke_width": { "type": "number" },
                    "stroke_color": { "type": "array", "items": { "type": "number" } },
                    "fill_color": { "type": "array", "items": { "type": "number" } }
                }
            }
        },
        {
            "name": "rnote_set_background",
            "description": "Set document background color and pattern (none|lines|grid|dots).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "color": { "type": "array", "items": { "type": "number" } },
                    "pattern": { "type": "string" },
                    "pattern_size": { "type": "array", "items": { "type": "number" } }
                }
            }
        },
        {
            "name": "rnote_search_text",
            "description": "Case-insensitive search across all text/Markdown/LaTeX strokes in a closed .rnote file or open tab.",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "query": { "type": "string" }
                }
            }
        },
        {
            "name": "rnote_list_pages",
            "description": "List all pages in the notebook with dimensions, stroke/handwriting/text/artifact/image counts, and text previews. Automatically syncs with the open tab if file_path is open in Rnote.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" }
                }
            }
        },
        {
            "name": "rnote_read_page",
            "description": "Read a page's full HTML code representation (numbered lines, embedded handwriting SVGs, text, shapes, images, HTML artifacts). Works like read_file.",
            "inputSchema": {
                "type": "object",
                "required": ["page_index"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "page_index": { "type": "integer" },
                    "start_line": { "type": "integer" },
                    "end_line": { "type": "integer" },
                    "include_image_data": { "type": "boolean" }
                }
            }
        },
        {
            "name": "rnote_grep_pages",
            "description": "Search across all pages' HTML code (text, handwriting, shapes, HTML/CSS/JS artifacts). Works like grep_search.",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "query": { "type": "string" }
                }
            }
        },
        {
            "name": "rnote_edit_page",
            "description": "Edit a page's HTML code via search-and-replace (target -> replacement) and sync live to the open document or directly into the .rnote file on disk.",
            "inputSchema": {
                "type": "object",
                "required": ["page_index", "target", "replacement"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "page_index": { "type": "integer" },
                    "target": { "type": "string" },
                    "replacement": { "type": "string" }
                }
            }
        },
        {
            "name": "rnote_write_page",
            "description": "Write/replace the full HTML of a page and sync live to the open document or directly into the .rnote file on disk.",
            "inputSchema": {
                "type": "object",
                "required": ["page_index", "html"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "page_index": { "type": "integer" },
                    "html": { "type": "string" }
                }
            }
        },
        {
            "name": "rnote_list_html_graphics",
            "description": "List all editable HTML/SVG artifacts in the document.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" }
                }
            }
        },
        {
            "name": "rnote_get_html_graphic",
            "description": "Get full HTML/CSS/JS source code of an artifact by stroke_id.",
            "inputSchema": {
                "type": "object",
                "required": ["stroke_id"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "stroke_id": { "type": "integer" }
                }
            }
        },
        {
            "name": "rnote_update_html_graphic",
            "description": "Update an existing HTML/CSS/JS artifact by stroke_id and re-render it in place.",
            "inputSchema": {
                "type": "object",
                "required": ["stroke_id"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "stroke_id": { "type": "integer" },
                    "html": { "type": "string" },
                    "css": { "type": "string" },
                    "js": { "type": "string" },
                    "width": { "type": "number" },
                    "height": { "type": "number" },
                    "animated": { "type": "boolean" },
                    "fps": { "type": "integer" },
                    "duration_ms": { "type": "integer" }
                }
            }
        },
        {
            "name": "rnote_render_page",
            "description": "Render a single page (0-based page_index) as PNG for visual inspection (defaults to bitmap_scalefactor=0.5 for speed). Optional file_path targets a closed .rnote file or matching open tab.",
            "inputSchema": {
                "type": "object",
                "required": ["page_index"],
                "properties": {
                    "file_path": { "type": "string" },
                    "tab_index": { "type": "integer" },
                    "page_index": { "type": "integer" },
                    "bitmap_scalefactor": { "type": "number", "default": 0.5 }
                }
            }
        }
    ])
}

async fn call_tool(name: &str, args: Value) -> anyhow::Result<Vec<Value>> {
    match name {
        "rnote_list_open_tabs" => {
            let resp = send_ipc(McpIpcRequest::ListOpenTabs)?;
            let pretty = serde_json::to_string_pretty(&resp)?;
            Ok(vec![json!({ "type": "text", "text": pretty })])
        }
        "rnote_get_document_context" => {
            let file_path = args.get("file_path").and_then(Value::as_str);
            let tab_index = parse_tab_index(&args)?;

            let data = if let Some(path) = file_path {
                if let Some(open_tab) = find_open_tab_for_file(path)? {
                    send_ipc(McpIpcRequest::InspectTab {
                        tab_index: Some(open_tab),
                    })?
                } else {
                    let engine = load_engine_from_file(Path::new(path)).await?;
                    serde_json::to_value(inspect_engine(&engine))?
                }
            } else {
                send_ipc(McpIpcRequest::InspectTab { tab_index })?
            };
            let pretty = serde_json::to_string_pretty(&data)?;
            Ok(vec![json!({ "type": "text", "text": pretty })])
        }
        "rnote_render_preview" => {
            let file_path = args.get("file_path").and_then(Value::as_str);
            let tab_index = parse_tab_index(&args)?;
            let scale = args
                .get("scale")
                .and_then(Value::as_f64)
                .filter(|s| s.is_finite())
                .map(|s| s.clamp(0.25, 3.0));

            let pages_base64: Vec<String> = if let Some(path) = file_path {
                if let Some(open_tab) = find_open_tab_for_file(path)? {
                    let data = send_ipc(McpIpcRequest::RenderTabPng {
                        tab_index: Some(open_tab),
                        bitmap_scalefactor: scale,
                    })?;
                    serde_json::from_value(
                        data.get("pages_base64_png")
                            .cloned()
                            .unwrap_or_else(|| json!([])),
                    )?
                } else {
                    let engine = load_engine_from_file(Path::new(path)).await?;
                    let mut prefs = DocPagesExportPrefs::default();
                    prefs.export_format = DocPagesExportFormat::Png;
                    if let Some(s) = scale {
                        prefs.bitmap_scalefactor = s;
                    }
                    let pages = engine.export_doc_pages(Some(prefs)).await??;
                    pages
                        .into_iter()
                        .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes))
                        .collect()
                }
            } else {
                let data = send_ipc(McpIpcRequest::RenderTabPng {
                    tab_index,
                    bitmap_scalefactor: scale,
                })?;
                serde_json::from_value(
                    data.get("pages_base64_png")
                        .cloned()
                        .unwrap_or_else(|| json!([])),
                )?
            };

            let mut content = Vec::with_capacity(pages_base64.len() + 1);
            content.push(json!({
                "type": "text",
                "text": format!("Rendered {} page(s) as PNG.", pages_base64.len())
            }));
            for b64 in pages_base64 {
                content.push(json!({
                    "type": "image",
                    "data": b64,
                    "mimeType": "image/png"
                }));
            }
            Ok(content)
        }
        "rnote_render_page" => {
            let page_index_u64 = args
                .get("page_index")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("Missing 'page_index' parameter"))?;
            let page_index = usize::try_from(page_index_u64)
                .map_err(|_| anyhow::anyhow!("'page_index' out of range"))?;
            let file_path = args.get("file_path").and_then(Value::as_str);
            let tab_index = parse_tab_index(&args)?;
            let scale = args
                .get("bitmap_scalefactor")
                .or_else(|| args.get("scale"))
                .and_then(Value::as_f64)
                .filter(|s| s.is_finite())
                .unwrap_or(0.5)
                .clamp(0.1, 3.0);

            let png_b64: String = if let Some(path) = file_path {
                if let Some(open_tab) = find_open_tab_for_file(path)? {
                    let data = send_ipc(McpIpcRequest::RenderTabPagePng {
                        tab_index: Some(open_tab),
                        page_index,
                        bitmap_scalefactor: Some(scale),
                    })?;
                    data.get("png_base64")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow::anyhow!("Missing 'png_base64' in IPC response"))?
                        .to_string()
                } else {
                    let engine = load_engine_from_file(Path::new(path)).await?;
                    let bytes = engine.export_doc_page_png(page_index, scale).await??;
                    base64::engine::general_purpose::STANDARD.encode(bytes)
                }
            } else {
                let data = send_ipc(McpIpcRequest::RenderTabPagePng {
                    tab_index,
                    page_index,
                    bitmap_scalefactor: Some(scale),
                })?;
                data.get("png_base64")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("Missing 'png_base64' in IPC response"))?
                    .to_string()
            };

            Ok(vec![
                json!({
                    "type": "text",
                    "text": format!("Rendered page_index {page_index} at scale {scale}.")
                }),
                json!({
                    "type": "image",
                    "data": png_b64,
                    "mimeType": "image/png"
                }),
            ])
        }
        "rnote_add_text" => {
            let mutation = McpMutation::AddText {
                text: req_str(&args, "text")?,
                x: req_f64(&args, "x")?,
                y: req_f64(&args, "y")?,
                font_size: args.get("font_size").and_then(Value::as_f64),
                color: parse_rgba(&args, "color")?,
                max_width: args.get("max_width").and_then(Value::as_f64),
                markdown_enabled: args.get("markdown_enabled").and_then(Value::as_bool),
            };
            execute_mutation(&args, mutation).await
        }
        "rnote_add_shape" => {
            let shape_val = args
                .get("shape")
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Missing 'shape' argument"))?;
            let shape: McpShapeSpec = serde_json::from_value(shape_val)?;
            let mutation = McpMutation::AddShape {
                shape,
                stroke_width: args.get("stroke_width").and_then(Value::as_f64),
                stroke_color: parse_rgba(&args, "stroke_color")?,
                fill_color: parse_rgba(&args, "fill_color")?,
            };
            execute_mutation(&args, mutation).await
        }
        "rnote_update_text" => {
            let stroke_id = args
                .get("stroke_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("Missing 'stroke_id'"))?;
            let text = req_str(&args, "text")?;
            execute_mutation(&args, McpMutation::UpdateText { stroke_id, text }).await
        }
        "rnote_delete_strokes" => {
            let ids_val = args
                .get("stroke_ids")
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Missing 'stroke_ids'"))?;
            let stroke_ids: Vec<u64> = serde_json::from_value(ids_val)?;
            execute_mutation(&args, McpMutation::DeleteStrokes { stroke_ids }).await
        }
        "rnote_add_html_graphic" => {
            let html = req_str(&args, "html")?;
            let css = args
                .get("css")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let js = args
                .get("js")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let x = req_f64(&args, "x")?;
            let y = req_f64(&args, "y")?;
            let width = args.get("width").and_then(Value::as_f64);
            let height = args.get("height").and_then(Value::as_f64);
            let animated = args.get("animated").and_then(Value::as_bool);
            let fps = args
                .get("fps")
                .and_then(Value::as_u64)
                .map(|n| n.clamp(1, 30) as u8);
            let duration_ms = args
                .get("duration_ms")
                .and_then(Value::as_u64)
                .map(|n| n.clamp(250, 15_000) as u32);
            execute_mutation(
                &args,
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
                },
            )
            .await
        }
        "rnote_move_strokes" => {
            let ids_val = args
                .get("stroke_ids")
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("Missing 'stroke_ids'"))?;
            let stroke_ids: Vec<u64> = serde_json::from_value(ids_val)?;
            let dx = req_f64(&args, "dx")?;
            let dy = req_f64(&args, "dy")?;
            execute_mutation(&args, McpMutation::MoveStrokes { stroke_ids, dx, dy }).await
        }
        "rnote_edit_shape" => {
            let stroke_id = args
                .get("stroke_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("Missing 'stroke_id'"))?;
            let shape = args
                .get("shape")
                .cloned()
                .map(serde_json::from_value)
                .transpose()?;
            let mutation = McpMutation::EditShape {
                stroke_id,
                shape,
                stroke_width: args.get("stroke_width").and_then(Value::as_f64),
                stroke_color: parse_rgba(&args, "stroke_color")?,
                fill_color: parse_rgba(&args, "fill_color")?,
            };
            execute_mutation(&args, mutation).await
        }
        "rnote_set_background" => {
            let mutation = McpMutation::SetBackground {
                color: parse_rgba(&args, "color")?,
                pattern: args
                    .get("pattern")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                pattern_size: args
                    .get("pattern_size")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()?,
            };
            execute_mutation(&args, mutation).await
        }
        "rnote_search_text"
        | "rnote_list_pages"
        | "rnote_read_page"
        | "rnote_grep_pages"
        | "rnote_list_html_graphics"
        | "rnote_get_html_graphic" => execute_engine_query(name, &args).await,
        "rnote_edit_page" => {
            let page_index = args
                .get("page_index")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("Missing 'page_index' parameter"))?
                as usize;
            let target = req_str(&args, "target")?;
            let replacement = req_str(&args, "replacement")?;
            execute_mutation(
                &args,
                McpMutation::EditPage {
                    page_index,
                    target,
                    replacement,
                },
            )
            .await
        }
        "rnote_write_page" => {
            let page_index = args
                .get("page_index")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("Missing 'page_index' parameter"))?
                as usize;
            let html = req_str(&args, "html")?;
            execute_mutation(&args, McpMutation::WritePage { page_index, html }).await
        }
        "rnote_update_html_graphic" => {
            let stroke_id = args
                .get("stroke_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow::anyhow!("Missing 'stroke_id' parameter"))?;
            let mutation = McpMutation::UpdateHtmlGraphic {
                stroke_id,
                html: args.get("html").and_then(Value::as_str).map(ToOwned::to_owned),
                css: args.get("css").and_then(Value::as_str).map(ToOwned::to_owned),
                js: args.get("js").and_then(Value::as_str).map(ToOwned::to_owned),
                width: args.get("width").and_then(Value::as_f64),
                height: args.get("height").and_then(Value::as_f64),
                animated: args.get("animated").and_then(Value::as_bool),
                fps: args
                    .get("fps")
                    .and_then(Value::as_u64)
                    .map(|n| n.clamp(1, 30) as u8),
                duration_ms: args
                    .get("duration_ms")
                    .and_then(Value::as_u64)
                    .map(|n| n.clamp(250, 15_000) as u32),
            };
            execute_mutation(&args, mutation).await
        }
        other => anyhow::bail!("Unknown tool: {other}"),
    }
}

fn find_open_tab_for_file(file_path: &str) -> anyhow::Result<Option<usize>> {
    let target = match std::fs::canonicalize(Path::new(file_path)) {
        Ok(p) => p,
        Err(_) => return Ok(None),
    };
    #[cfg(unix)]
    let tabs_val = {
        let sock_path = default_ipc_socket_path();
        if !sock_path.exists() {
            return Ok(None);
        }
        match send_ipc(McpIpcRequest::ListOpenTabs) {
            Ok(v) => v,
            Err(e) => {
                // Only treat as "not running" if connecting to the socket failed;
                // if Rnote is running and IPC failed, abort rather than touching an open file on disk.
                if e.to_string()
                    .starts_with("Could not connect to running Rnote GUI")
                {
                    return Ok(None);
                }
                return Err(e);
            }
        }
    };
    #[cfg(not(unix))]
    let tabs_val = match send_ipc(McpIpcRequest::ListOpenTabs) {
        Ok(v) => v,
        Err(_) => return Ok(None),
    };

    let Some(tabs) = tabs_val
        .as_array()
        .or_else(|| tabs_val.get("tabs").and_then(Value::as_array))
    else {
        return Ok(None);
    };
    for tab in tabs {
        if let Some(tab_file) = tab
            .get("file_path")
            .or_else(|| tab.get("file"))
            .and_then(Value::as_str)
            && let Ok(canon) = std::fs::canonicalize(Path::new(tab_file))
            && canon == target
        {
            return Ok(tab
                .get("tab_index")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok()));
        }
    }
    Ok(None)
}

async fn execute_engine_query(name: &str, args: &Value) -> anyhow::Result<Vec<Value>> {
    let file_path = args.get("file_path").and_then(Value::as_str);
    let tab_index = parse_tab_index(args)?;

    let data = if let Some(path_str) = file_path {
        if let Some(open_tab) = find_open_tab_for_file(path_str)? {
            send_ipc(McpIpcRequest::ExecuteTool {
                tab_index: Some(open_tab),
                name: name.to_string(),
                args: args.clone(),
            })?
        } else {
            let mut engine = load_engine_from_file(Path::new(path_str)).await?;
            let (res, _) = rnote_engine::mcp::execute_engine_tool(&mut engine, name, args)?;
            res
        }
    } else {
        send_ipc(McpIpcRequest::ExecuteTool {
            tab_index,
            name: name.to_string(),
            args: args.clone(),
        })?
    };

    let pretty = serde_json::to_string_pretty(&data)?;
    Ok(vec![json!({ "type": "text", "text": pretty })])
}

fn parse_tab_index(args: &Value) -> anyhow::Result<Option<usize>> {
    match args.get("tab_index") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| anyhow::anyhow!("Invalid 'tab_index': expected a non-negative integer")),
    }
}

async fn execute_mutation(args: &Value, mutation: McpMutation) -> anyhow::Result<Vec<Value>> {
    let file_path = args.get("file_path").and_then(Value::as_str);
    let tab_index = parse_tab_index(args)?;

    let data = if let Some(path_str) = file_path {
        if let Some(open_tab) = find_open_tab_for_file(path_str)? {
            send_ipc(McpIpcRequest::MutateTab {
                tab_index: Some(open_tab),
                mutation,
            })?
        } else {
            let path = Path::new(path_str);
            let mut engine = load_engine_from_file(path).await?;
            let (res, _) = apply_mutation(&mut engine, mutation)?;
            save_engine_to_file(&engine, path).await?;
            serde_json::to_value(res)?
        }
    } else {
        send_ipc(McpIpcRequest::MutateTab {
            tab_index,
            mutation,
        })?
    };

    let pretty = serde_json::to_string_pretty(&data)?;
    Ok(vec![json!({ "type": "text", "text": pretty })])
}

async fn load_engine_from_file(path: &Path) -> anyhow::Result<Engine> {
    let bytes = smol::fs::read(path).await?;
    let snapshot = EngineSnapshot::load_from_rnote_bytes(bytes).await?;
    let mut engine = Engine::default();
    let _ = engine.load_snapshot(snapshot);
    Ok(engine)
}

async fn save_engine_to_file(engine: &Engine, path: &Path) -> anyhow::Result<()> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("document.rnote")
        .to_string();
    let bytes = engine.save_as_rnote_bytes(file_name).await??;
    let path_buf = path.to_path_buf();
    smol::unblock(move || rnote_engine::utils::atomic_save_to_file(&path_buf, &bytes)).await?;
    Ok(())
}

#[cfg(unix)]
fn send_ipc(req: McpIpcRequest) -> anyhow::Result<Value> {
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let sock_path = default_ipc_socket_path();
    let mut stream = UnixStream::connect(&sock_path).map_err(|e| {
        anyhow::anyhow!(
            "Could not connect to running Rnote GUI at '{}' ({e}). Is Rnote open, or pass 'file_path' for a closed .rnote file.",
            sock_path.display()
        )
    })?;
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));

    let payload = serde_json::to_string(&req)?;
    writeln!(stream, "{payload}")?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        anyhow::bail!("Rnote GUI closed the IPC connection without sending a response");
    }
    let resp: McpIpcResponse = serde_json::from_str(line.trim())?;
    if resp.ok {
        Ok(resp.data.unwrap_or(Value::Null))
    } else {
        anyhow::bail!(
            "{}",
            resp.error.unwrap_or_else(|| "Unknown IPC error".into())
        )
    }
}

#[cfg(not(unix))]
fn send_ipc(_req: McpIpcRequest) -> anyhow::Result<Value> {
    anyhow::bail!(
        "Live GUI IPC is currently only supported on Unix platforms; pass 'file_path' to inspect/edit closed .rnote files."
    )
}

fn req_str(args: &Value, key: &str) -> anyhow::Result<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| anyhow::anyhow!("Missing string argument '{key}'"))
}

fn req_f64(args: &Value, key: &str) -> anyhow::Result<f64> {
    args.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| anyhow::anyhow!("Missing numeric argument '{key}'"))
}

fn parse_rgba(args: &Value, key: &str) -> anyhow::Result<Option<[f64; 4]>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => Ok(Some(serde_json::from_value(v.clone())?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_initialize_and_tools_list() {
        smol::block_on(async {
            let init = handle_jsonrpc_line(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            )
            .await
            .unwrap();
            assert!(init.error.is_none());
            assert_eq!(
                init.result.unwrap()["serverInfo"]["name"],
                Value::String("rnote-mcp".to_string())
            );

            let list = handle_jsonrpc_line(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
            )
            .await
            .unwrap();
            assert!(list.error.is_none());
            let tools = list.result.unwrap()["tools"].as_array().unwrap().len();
            assert_eq!(tools, 21);
        });
    }

    #[test]
    fn mcp_closed_file_roundtrip() {
        smol::block_on(async {
            let file_path =
                std::env::temp_dir().join(format!("rnote_mcp_test_{}.rnote", std::process::id()));
            let engine = Engine::default();
            save_engine_to_file(&engine, &file_path).await.unwrap();

            let add_res = call_tool(
                "rnote_add_text",
                json!({
                    "file_path": file_path.to_str().unwrap(),
                    "text": "Test note from MCP",
                    "x": 50.0,
                    "y": 60.0
                }),
            )
            .await
            .unwrap();
            assert!(!add_res.is_empty());

            let ctx_res = call_tool(
                "rnote_get_document_context",
                json!({
                    "file_path": file_path.to_str().unwrap()
                }),
            )
            .await
            .unwrap();
            let text = ctx_res[0]["text"].as_str().unwrap();
            assert!(text.contains("Test note from MCP"));

            let _ = std::fs::remove_file(&file_path);
        });
    }
}
