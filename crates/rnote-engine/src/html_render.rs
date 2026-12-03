//! HTML, CSS, and JavaScript graphic rendering into Rnote strokes.
//!
//! Supports:
//! 1. Pure `<svg>...</svg>` blocks (when no JS execution is required) rendered
//!    directly as crisp `Stroke::VectorImage` via `usvg`/`librsvg`.
//! 2. Full HTML + CSS + JavaScript (Canvas2D, SVG-generating JS, CSS layouts,
//!    charts/diagrams) rendered via a headless Chromium-based browser on `PATH`
//!    into a transparent `Stroke::BitmapImage`.

use crate::Image;
use crate::strokes::resize::ImageSizeOption;
use crate::strokes::{BitmapImage, Stroke, VectorImage};
use base64::Engine as _;
use p2d::math::Vector2;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

fn default_artifact_width() -> f64 {
    400.0
}

fn default_artifact_height() -> f64 {
    300.0
}

fn default_artifact_fps() -> u8 {
    15
}

fn default_artifact_duration_ms() -> u32 {
    3000
}

/// Source code and rendering parameters attached to an editable HTML/SVG artifact stroke.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HtmlArtifactSource {
    pub html: String,
    pub css: String,
    pub js: String,
    #[serde(default = "default_artifact_width")]
    pub width: f64,
    #[serde(default = "default_artifact_height")]
    pub height: f64,
    pub animated: bool,
    #[serde(default = "default_artifact_fps")]
    pub fps: u8,
    #[serde(default = "default_artifact_duration_ms")]
    pub duration_ms: u32,
}

impl Default for HtmlArtifactSource {
    fn default() -> Self {
        Self {
            html: String::new(),
            css: String::new(),
            js: String::new(),
            width: default_artifact_width(),
            height: default_artifact_height(),
            animated: false,
            fps: default_artifact_fps(),
            duration_ms: default_artifact_duration_ms(),
        }
    }
}

/// Returns `true` when the artifact should be captured as a multi-frame animation.
pub fn should_animate(html: &str, css: &str, js: &str, explicit: Option<bool>) -> bool {
    if let Some(flag) = explicit {
        return flag;
    }
    let css_l = css.to_ascii_lowercase();
    let html_l = html.to_ascii_lowercase();
    css_l.contains("@keyframes")
        || css_l.contains("animation:")
        || css_l.contains("animation-name:")
        || html_l.contains("<animate")
        || html_l.contains("<set ")
        || js.contains("requestAnimationFrame")
        || js.contains("setInterval")
}

/// Wraps HTML, CSS, and JavaScript into a self-contained HTML5 document.
pub fn build_html_document(html: &str, css: &str, js: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<style>\nhtml, body {{ margin: 0; padding: 0; background: transparent; }}\n{css}\n</style>\n</head>\n<body>\n{html}\n<script>\n{js}\n</script>\n</body>\n</html>\n"
    )
}

/// Extracts a single inline `<svg ...>...</svg>` block if present.
///
/// Returns `None` if there is no closing `</svg>` or if multiple `<svg` roots
/// are present (which cannot be parsed as a single standalone SVG document).
pub fn extract_inline_svg(html: &str) -> Option<&str> {
    let start = html.find("<svg")?;
    let rest = &html[start..];
    let end_rel = rest.find("</svg>")?;
    let candidate = &rest[..end_rel + "</svg>".len()];
    // Reject nested/multiple <svg> blocks that would produce invalid standalone XML.
    if rest[end_rel + "</svg>".len()..].contains("<svg") {
        return None;
    }
    Some(candidate)
}

fn is_pure_inline_svg(html: &str) -> Option<&str> {
    let trimmed = html.trim();
    let svg = extract_inline_svg(trimmed)?;
    if svg.len() == trimmed.len() {
        Some(svg)
    } else {
        None
    }
}

fn ensure_svg_xmlns(svg: &str) -> Cow<'_, str> {
    let tag_end = svg.find('>').unwrap_or(svg.len());
    if svg[..tag_end].contains("xmlns=") {
        Cow::Borrowed(svg)
    } else if let Some(after_tag) = svg.strip_prefix("<svg") {
        Cow::Owned(format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\"{after_tag}"
        ))
    } else {
        Cow::Borrowed(svg)
    }
}

fn find_headless_browser() -> Option<&'static str> {
    static CACHED_BROWSER: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    if let Some(&bin) = CACHED_BROWSER.get() {
        return Some(bin);
    }
    const CANDIDATES: &[&str] = &[
        "chromium",
        "chromium-browser",
        "google-chrome",
        "google-chrome-stable",
        "msedge",
    ];
    for bin in CANDIDATES {
        if Command::new(bin)
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success())
        {
            let _ = CACHED_BROWSER.set(*bin);
            return Some(*bin);
        }
    }
    None
}

/// Renders HTML + CSS + JavaScript into a `Stroke::VectorImage` or `Stroke::BitmapImage`
/// placed at `pos` with target size `(width, height)`.
pub fn render_html_graphic(
    html: &str,
    css: &str,
    js: &str,
    pos: Vector2,
    width: f64,
    height: f64,
) -> anyhow::Result<Stroke> {
    render_html_artifact(html, css, js, pos, width, height, None, 15, 3000)
}

/// Renders HTML + CSS + JavaScript into an editable `Stroke::VectorImage` or
/// (optionally animated) `Stroke::BitmapImage` placed at `pos`.
#[allow(clippy::too_many_arguments)]
pub fn render_html_artifact(
    html: &str,
    css: &str,
    js: &str,
    pos: Vector2,
    width: f64,
    height: f64,
    animated: Option<bool>,
    fps: u8,
    duration_ms: u32,
) -> anyhow::Result<Stroke> {
    let w = if width.is_finite() { width } else { 400.0 }.clamp(32.0, 4096.0);
    let h = if height.is_finite() { height } else { 300.0 }.clamp(32.0, 4096.0);
    let fps = fps.clamp(1, 30);
    let duration_ms = duration_ms.clamp(250, 15_000);
    let animate = should_animate(html, css, js, animated);

    let source = HtmlArtifactSource {
        html: html.to_string(),
        css: css.to_string(),
        js: js.to_string(),
        width: w,
        height: h,
        animated: animate,
        fps,
        duration_ms,
    };

    // Fast path: pure static SVG with no JavaScript, custom CSS rules, or animation.
    if !animate
        && js.trim().is_empty()
        && css.trim().is_empty()
        && let Some(svg_str) = is_pure_inline_svg(html)
    {
        let svg_str = ensure_svg_xmlns(svg_str);
        let mut vector = VectorImage::from_svg_str(
            &svg_str,
            pos,
            ImageSizeOption::ImposeSize(Vector2::new(w, h)),
        )?;
        vector.html_source = Some(source);
        return Ok(Stroke::VectorImage(vector));
    }

    let Some(browser) = find_headless_browser() else {
        // Fallback: if there is an inline <svg> and no JS, try rendering the SVG directly.
        if js.trim().is_empty()
            && let Some(svg_str) = extract_inline_svg(html)
        {
            let svg_str = ensure_svg_xmlns(svg_str);
            let mut vector = VectorImage::from_svg_str(
                &svg_str,
                pos,
                ImageSizeOption::ImposeSize(Vector2::new(w, h)),
            )?;
            vector.html_source = Some(source);
            return Ok(Stroke::VectorImage(vector));
        }
        anyhow::bail!(
            "No headless Chromium/Chrome binary found on PATH to execute HTML/CSS/JS, and no static <svg> fallback was found."
        );
    };

    let doc = build_html_document(html, css, js);
    let w_px = w.round() as u32;
    let h_px = h.round() as u32;

    if animate
        && let Ok(frames) =
            capture_animated_frames_cdp(browser, &doc, w_px, h_px, fps, duration_ms)
        && frames.len() > 1
    {
        let mut bitmap = BitmapImage::from_image(
            frames[0].clone(),
            pos,
            ImageSizeOption::ImposeSize(Vector2::new(w, h)),
        );
        bitmap.animation_frames = frames;
        bitmap.animation_fps = fps;
        bitmap.html_source = Some(source);
        return Ok(Stroke::BitmapImage(bitmap));
    }

    let tmp_dir = tempfile::Builder::new().prefix("rnote_html_").tempdir()?;
    let html_path = tmp_dir.path().join("graphic.html");
    let png_path = tmp_dir.path().join("graphic.png");

    std::fs::write(&html_path, doc)?;

    let screenshot_arg = format!("--screenshot={}", png_path.display());
    let size_arg = format!("--window-size={w_px},{h_px}");
    let url_arg = format!("file://{}", html_path.display());

    let mut child = Command::new(browser)
        .args([
            "--headless",
            "--no-sandbox",
            "--disable-gpu",
            "--hide-scrollbars",
            "--default-background-color=00000000",
            &size_arg,
            &screenshot_arg,
            &url_arg,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()?;

    let stderr_handle = child.stderr.take().map(|mut err_pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err_pipe.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    });

    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        match child.try_wait()? {
            Some(status) => break status,
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    anyhow::bail!(
                        "Headless browser '{}' timed out after 15s rendering HTML graphic",
                        browser
                    );
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    };

    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    if !status.success() || !png_path.exists() {
        anyhow::bail!(
            "Headless browser '{}' failed to render HTML graphic: {}",
            browser,
            stderr
        );
    }

    let png_bytes = std::fs::read(&png_path)?;
    let mut bitmap = BitmapImage::from_image_bytes(
        &png_bytes,
        pos,
        ImageSizeOption::ImposeSize(Vector2::new(w, h)),
    )?;
    bitmap.html_source = Some(source);
    Ok(Stroke::BitmapImage(bitmap))
}

fn capture_animated_frames_cdp(
    browser: &str,
    full_html: &str,
    w_px: u32,
    h_px: u32,
    fps: u8,
    duration_ms: u32,
) -> anyhow::Result<Vec<Image>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let http_port = listener.local_addr()?.port();
    let stop_server = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop_server);
    let html_bytes = full_html.as_bytes().to_vec();

    let server_thread = std::thread::spawn(move || {
        while !stop_clone.load(Ordering::Relaxed) {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            if stop_clone.load(Ordering::Relaxed) {
                break;
            }
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                html_bytes.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&html_bytes);
        }
    });

    let user_data = tempfile::Builder::new().prefix("rnote_cdp_").tempdir()?;
    let size_arg = format!("--window-size={w_px},{h_px}");
    let data_dir_arg = format!("--user-data-dir={}", user_data.path().display());
    let url_arg = format!("http://127.0.0.1:{http_port}/");

    let mut child = Command::new(browser)
        .args([
            "--headless",
            "--no-sandbox",
            "--disable-gpu",
            "--hide-scrollbars",
            "--remote-debugging-port=0",
            &data_dir_arg,
            &size_arg,
            &url_arg,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()?;

    let result = (|| -> anyhow::Result<Vec<Image>> {
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| anyhow::anyhow!("Missing Chromium stderr pipe"))?;
        let cdp_port = wait_for_cdp_port(stderr, Duration::from_secs(10))?;

        let ws_path = fetch_page_ws_path(cdp_port)?;
        let mut ws = TcpStream::connect(("127.0.0.1", cdp_port))?;
        ws.set_read_timeout(Some(Duration::from_secs(5)))?;
        ws.set_write_timeout(Some(Duration::from_secs(5)))?;
        ws_handshake(&mut ws, cdp_port, &ws_path)?;

        let mut next_id = 1u64;
        let _ = cdp_call(
            &mut ws,
            &mut next_id,
            "Emulation.setDeviceMetricsOverride",
            serde_json::json!({
                "width": w_px,
                "height": h_px,
                "deviceScaleFactor": 1,
                "mobile": false
            }),
        );
        // Enable transparent background for screenshots
        let _ = cdp_call(
            &mut ws,
            &mut next_id,
            "Emulation.setDefaultBackgroundColorOverride",
            serde_json::json!({"color": {"r": 0, "g": 0, "b": 0, "a": 0}}),
        );

        std::thread::sleep(Duration::from_millis(120));

        let total_frames = ((fps as u32 * duration_ms) / 1000).clamp(2, 60) as usize;
        let frame_interval = Duration::from_millis((1000 / fps as u64).max(33));
        let mut frames = Vec::with_capacity(total_frames);

        for idx in 0..total_frames {
            let tick_start = Instant::now();
            let resp = cdp_call(
                &mut ws,
                &mut next_id,
                "Page.captureScreenshot",
                serde_json::json!({
                    "format": "png",
                    "clip": {
                        "x": 0,
                        "y": 0,
                        "width": w_px,
                        "height": h_px,
                        "scale": 1
                    }
                }),
            )?;
            if let Some(b64) = resp
                .get("result")
                .and_then(|r| r.get("data"))
                .and_then(|d| d.as_str())
                && let Ok(png_bytes) = base64::engine::general_purpose::STANDARD.decode(b64)
                && let Ok(img) = Image::try_from_encoded_bytes(&png_bytes)
            {
                frames.push(img);
            }
            if idx + 1 < total_frames {
                let elapsed = tick_start.elapsed();
                if elapsed < frame_interval {
                    std::thread::sleep(frame_interval - elapsed);
                }
            }
        }
        Ok(frames)
    })();

    let _ = child.kill();
    let _ = child.wait();
    stop_server.store(true, Ordering::Relaxed);
    let _ = TcpStream::connect(("127.0.0.1", http_port));
    let _ = server_thread.join();

    result
}

fn wait_for_cdp_port(stderr: std::process::ChildStderr, timeout: Duration) -> anyhow::Result<u16> {
    use std::io::{BufRead, BufReader};
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let reader = BufReader::new(stderr);
        for line in reader.lines().map_while(Result::ok) {
            if let Some(pos) = line.find("DevTools listening on ws://127.0.0.1:") {
                let rest = &line[pos + "DevTools listening on ws://127.0.0.1:".len()..];
                if let Some(port_str) = rest.split('/').next()
                    && let Ok(port) = port_str.parse::<u16>()
                {
                    let _ = tx.send(port);
                    break;
                }
            }
        }
    });
    rx.recv_timeout(timeout)
        .map_err(|_| anyhow::anyhow!("Timed out waiting for Chromium DevTools port"))
}

fn fetch_page_ws_path(cdp_port: u16) -> anyhow::Result<String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", cdp_port)) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let req = format!("GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:{cdp_port}\r\nConnection: close\r\n\r\n");
            if stream.write_all(req.as_bytes()).is_ok() {
                let mut raw = String::new();
                let _ = stream.read_to_string(&mut raw);
                if let Some((_, body)) = raw.split_once("\r\n\r\n")
                    && let Ok(list) = serde_json::from_str::<serde_json::Value>(body)
                    && let Some(arr) = list.as_array()
                {
                    for item in arr {
                        if item.get("type").and_then(|v| v.as_str()) == Some("page")
                            && let Some(ws_url) =
                                item.get("webSocketDebuggerUrl").and_then(|v| v.as_str())
                            && let Some(idx) = ws_url.find("/devtools/")
                        {
                            return Ok(ws_url[idx..].to_string());
                        }
                    }
                }
            }
        }
        if Instant::now() >= deadline {
            anyhow::bail!("Could not find Chromium CDP page target");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn ws_handshake(stream: &mut TcpStream, port: u16, path: &str) -> anyhow::Result<()> {
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(req.as_bytes())?;
    let mut header_buf = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while header_buf.len() < 8192 {
        stream.read_exact(&mut byte)?;
        header_buf.push(byte[0]);
        if header_buf.ends_with(b"\r\n\r\n") {
            let text = String::from_utf8_lossy(&header_buf);
            if text.contains("101") {
                return Ok(());
            }
            anyhow::bail!("WebSocket handshake rejected: {text}");
        }
    }
    anyhow::bail!("WebSocket handshake header too large")
}

fn ws_send_text(stream: &mut TcpStream, text: &str) -> anyhow::Result<()> {
    let payload = text.as_bytes();
    let mut frame = Vec::with_capacity(payload.len() + 14);
    frame.push(0x81); // FIN + text
    let mask = [0x12u8, 0x34, 0x56, 0x78];
    if payload.len() <= 125 {
        frame.push(0x80 | payload.len() as u8);
    } else if payload.len() <= u16::MAX as usize {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, &b) in payload.iter().enumerate() {
        frame.push(b ^ mask[i % 4]);
    }
    stream.write_all(&frame)?;
    Ok(())
}

fn ws_read_text(stream: &mut TcpStream) -> anyhow::Result<String> {
    let mut msg = Vec::new();
    loop {
        let mut h = [0u8; 2];
        stream.read_exact(&mut h)?;
        let fin = (h[0] & 0x80) != 0;
        let opcode = h[0] & 0x0f;
        let masked = (h[1] & 0x80) != 0;
        let mut len = (h[1] & 0x7f) as u64;
        if len == 126 {
            let mut ext = [0u8; 2];
            stream.read_exact(&mut ext)?;
            len = u16::from_be_bytes(ext) as u64;
        } else if len == 127 {
            let mut ext = [0u8; 8];
            stream.read_exact(&mut ext)?;
            len = u64::from_be_bytes(ext);
        }
        let mask_key = if masked {
            let mut k = [0u8; 4];
            stream.read_exact(&mut k)?;
            Some(k)
        } else {
            None
        };
        const MAX_WS_FRAME_BYTES: u64 = 128 * 1024 * 1024;
        if len > MAX_WS_FRAME_BYTES {
            anyhow::bail!("CDP WebSocket frame exceeds size limit ({len} bytes)");
        }
        let mut payload = vec![0u8; len as usize];
        stream.read_exact(&mut payload)?;
        if let Some(k) = mask_key {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= k[i % 4];
            }
        }
        if opcode == 0x8 {
            anyhow::bail!("CDP WebSocket closed");
        } else if opcode == 0x9 || opcode == 0xA {
            // Ignore ping/pong control frames
            continue;
        }
        msg.extend_from_slice(&payload);
        if fin {
            return Ok(String::from_utf8_lossy(&msg).into_owned());
        }
    }
}

fn cdp_call(
    stream: &mut TcpStream,
    next_id: &mut u64,
    method: &str,
    params: serde_json::Value,
) -> anyhow::Result<serde_json::Value> {
    let id = *next_id;
    *next_id += 1;
    let msg = serde_json::json!({
        "id": id,
        "method": method,
        "params": params,
    });
    ws_send_text(stream, &msg.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if Instant::now() >= deadline {
            anyhow::bail!("Timed out waiting for CDP response to '{method}'");
        }
        let raw = ws_read_text(stream)?;
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
            && val.get("id").and_then(|v| v.as_u64()) == Some(id)
        {
            return Ok(val);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_inline_svg_html_to_vector_image() {
        let html =
            r#"<svg width="120" height="80"><rect width="120" height="80" fill="blue"/></svg>"#;
        let stroke = render_html_graphic(html, "", "", Vector2::new(50.0, 60.0), 240.0, 160.0)
            .expect("svg render");
        assert!(matches!(stroke, Stroke::VectorImage(_)));
    }

    #[test]
    fn mixed_html_is_not_treated_as_pure_svg_and_multi_svg_is_rejected() {
        let mixed = r#"<h1>Title</h1><svg width="10" height="10"></svg>"#;
        assert!(is_pure_inline_svg(mixed).is_none());
        assert!(extract_inline_svg(mixed).is_some());

        let multi = r#"<svg width="10" height="10"></svg><svg width="20" height="20"></svg>"#;
        assert!(extract_inline_svg(multi).is_none());
    }
}
