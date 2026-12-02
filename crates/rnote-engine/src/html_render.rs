//! HTML, CSS, and JavaScript graphic rendering into Rnote strokes.
//!
//! Supports:
//! 1. Pure `<svg>...</svg>` blocks (when no JS execution is required) rendered
//!    directly as crisp `Stroke::VectorImage` via `usvg`/`librsvg`.
//! 2. Full HTML + CSS + JavaScript (Canvas2D, SVG-generating JS, CSS layouts,
//!    charts/diagrams) rendered via a headless Chromium-based browser on `PATH`
//!    into a transparent `Stroke::BitmapImage`.

use crate::strokes::resize::ImageSizeOption;
use crate::strokes::{BitmapImage, Stroke, VectorImage};
use p2d::math::Vector2;
use std::borrow::Cow;
use std::process::Command;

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
    let w = if width.is_finite() { width } else { 400.0 }.clamp(32.0, 4096.0);
    let h = if height.is_finite() { height } else { 300.0 }.clamp(32.0, 4096.0);

    // Fast path: pure static SVG with no JavaScript, custom CSS rules, or surrounding HTML.
    if js.trim().is_empty()
        && css.trim().is_empty()
        && let Some(svg_str) = is_pure_inline_svg(html)
    {
        let svg_str = ensure_svg_xmlns(svg_str);
        let vector = VectorImage::from_svg_str(
            &svg_str,
            pos,
            ImageSizeOption::ImposeSize(Vector2::new(w, h)),
        )?;
        return Ok(Stroke::VectorImage(vector));
    }

    let Some(browser) = find_headless_browser() else {
        // Fallback: if there is an inline <svg> and no JS, try rendering the SVG directly.
        if js.trim().is_empty()
            && let Some(svg_str) = extract_inline_svg(html)
        {
            let svg_str = ensure_svg_xmlns(svg_str);
            let vector = VectorImage::from_svg_str(
                &svg_str,
                pos,
                ImageSizeOption::ImposeSize(Vector2::new(w, h)),
            )?;
            return Ok(Stroke::VectorImage(vector));
        }
        anyhow::bail!(
            "No headless Chromium/Chrome binary found on PATH to execute HTML/CSS/JS, and no static <svg> fallback was found."
        );
    };

    let tmp_dir = tempfile::Builder::new().prefix("rnote_html_").tempdir()?;
    let html_path = tmp_dir.path().join("graphic.html");
    let png_path = tmp_dir.path().join("graphic.png");

    let doc = build_html_document(html, css, js);
    std::fs::write(&html_path, doc)?;

    let w_px = w.round() as u32;
    let h_px = h.round() as u32;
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
            use std::io::Read;
            let mut buf = Vec::new();
            let _ = err_pipe.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    });

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let status = loop {
        match child.try_wait()? {
            Some(status) => break status,
            None => {
                if std::time::Instant::now() >= deadline {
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
                std::thread::sleep(std::time::Duration::from_millis(25));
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
    let bitmap = BitmapImage::from_image_bytes(
        &png_bytes,
        pos,
        ImageSizeOption::ImposeSize(Vector2::new(w, h)),
    )?;
    Ok(Stroke::BitmapImage(bitmap))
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
