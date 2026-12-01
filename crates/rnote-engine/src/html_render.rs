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
use std::process::Command;

/// Wraps HTML, CSS, and JavaScript into a self-contained HTML5 document.
pub fn build_html_document(html: &str, css: &str, js: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<style>\nhtml, body {{ margin: 0; padding: 0; background: transparent; }}\n{css}\n</style>\n</head>\n<body>\n{html}\n<script>\n{js}\n</script>\n</body>\n</html>\n"
    )
}

/// Extracts an inline `<svg ...>...</svg>` block if present.
pub fn extract_inline_svg(html: &str) -> Option<&str> {
    let start = html.find("<svg")?;
    let end_rel = html[start..].rfind("</svg>")?;
    Some(&html[start..start + end_rel + "</svg>".len()])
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
    let w = width.clamp(32.0, 4096.0);
    let h = height.clamp(32.0, 4096.0);

    // Fast path: static SVG with no JavaScript or custom CSS rules.
    if js.trim().is_empty()
        && css.trim().is_empty()
        && let Some(svg_str) = extract_inline_svg(html)
    {
        let vector = VectorImage::from_svg_str(
            svg_str,
            pos,
            ImageSizeOption::ImposeSize(Vector2::new(w, h)),
        )?;
        return Ok(Stroke::VectorImage(vector));
    }

    let Some(browser) = find_headless_browser() else {
        // Fallback: if there is an inline <svg> even with CSS, try rendering the SVG.
        if let Some(svg_str) = extract_inline_svg(html)
            && js.trim().is_empty()
        {
            let vector = VectorImage::from_svg_str(
                svg_str,
                pos,
                ImageSizeOption::ImposeSize(Vector2::new(w, h)),
            )?;
            return Ok(Stroke::VectorImage(vector));
        }
        anyhow::bail!(
            "No headless Chromium/Chrome binary found on PATH to execute HTML/CSS/JS, and no static <svg> fallback was found."
        );
    };

    let tmp_dir = std::env::temp_dir();
    let unique = format!(
        "rnote_html_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let html_path = tmp_dir.join(format!("{unique}.html"));
    let png_path = tmp_dir.join(format!("{unique}.png"));

    let doc = build_html_document(html, css, js);
    std::fs::write(&html_path, doc)?;

    let w_px = w.round() as u32;
    let h_px = h.round() as u32;
    let screenshot_arg = format!("--screenshot={}", png_path.display());
    let size_arg = format!("--window-size={w_px},{h_px}");
    let url_arg = format!("file://{}", html_path.display());

    let output = Command::new(browser)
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
        .output();

    let _ = std::fs::remove_file(&html_path);
    let output = output?;
    if !output.status.success() || !png_path.exists() {
        let _ = std::fs::remove_file(&png_path);
        anyhow::bail!(
            "Headless browser '{}' failed to render HTML graphic: {}",
            browser,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let png_bytes = std::fs::read(&png_path)?;
    let _ = std::fs::remove_file(&png_path);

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
        let html = r#"<div class="wrap"><svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="blue"/></svg></div>"#;
        let stroke = render_html_graphic(html, "", "", Vector2::new(50.0, 60.0), 240.0, 160.0)
            .expect("svg render");
        assert!(matches!(stroke, Stroke::VectorImage(_)));
    }
}
