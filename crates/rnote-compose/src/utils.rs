// Imports
use p2d::bounding_volume::Aabb;
use rand::{RngExt, SeedableRng};
use std::sync::LazyLock;

/// Matches when a Xml header is present
const XML_HEADER_PATTERN: &str = r"<\?xml[^\?>]*\?>";
static XML_HEADER_REGEX: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(XML_HEADER_PATTERN).unwrap());

/// Check if a Xml header is present
pub fn check_xml_header(svg: &str) -> bool {
    XML_HEADER_REGEX.is_match(svg)
}

/// Adds a Xml header to the &str
pub fn add_xml_header(svg: &str) -> String {
    if !XML_HEADER_REGEX.is_match(svg) {
        String::from(r#"<?xml version="1.0" standalone="no"?>"#) + "\n" + svg
    } else {
        String::from(svg)
    }
}

/// Remove the Xml header from the &str, if present.
pub fn remove_xml_header(svg: &str) -> String {
    String::from(XML_HEADER_REGEX.replace_all(svg, ""))
}

/// Remove the root svg element from a svg document, leaving only its content.
/// Returns the (header-free) input unchanged if it does not contain a svg root element.
pub fn remove_svg_root(svg: &str) -> String {
    let svg = remove_xml_header(svg);
    let svg = svg.trim_start();
    let Some(root_open_end) = svg.find('>') else {
        return String::from(svg);
    };
    let root_open = &svg[..root_open_end];
    if !root_open.starts_with("<svg") {
        return String::from(svg);
    }
    if root_open.ends_with('/') {
        // self-closing root element without content
        return String::new();
    }
    let content = &svg[root_open_end + 1..];
    match content.rfind("</svg>") {
        Some(root_close_start) => String::from(&content[..root_close_start]),
        None => String::from(svg),
    }
}

/// Wrap a Svg root element around the Svg string.
pub fn wrap_svg_root(
    svg_data: &str,
    bounds: Option<Aabb>,
    viewbox: Option<Aabb>,
    preserve_aspectratio: bool,
) -> String {
    let (x, y, width, height) = if let Some(bounds) = bounds {
        let x = format!("{:.3}", bounds.mins.x);
        let y = format!("{:.3}", bounds.mins.y);
        let width = format!("{:.3}", bounds.extents().x);
        let height = format!("{:.3}", bounds.extents().y);
        (x, y, width, height)
    } else {
        (
            String::from("0"),
            String::from("0"),
            String::from("100%"),
            String::from("100%"),
        )
    };

    let viewbox = if let Some(viewbox) = viewbox {
        format!(
            "{:.3} {:.3} {:.3} {:.3}",
            viewbox.mins.x,
            viewbox.mins.y,
            viewbox.extents().x,
            viewbox.extents().y
        )
    } else {
        String::from("")
    };
    let preserve_aspectratio = if preserve_aspectratio {
        String::from("xMidyMid")
    } else {
        String::from("none")
    };

    let svg_root = svg::node::element::SVG::new()
        .set("xmlns", "http://www.w3.org/2000/svg")
        .set("xmlns:svg", "http://www.w3.org/2000/svg")
        .set("xmlns:xlink", "http://www.w3.org/1999/xlink")
        .set("x", x.as_str())
        .set("y", y.as_str())
        .set("width", width.as_str())
        .set("height", height.as_str())
        .set("viewBox", viewbox.as_str())
        .set("preserveAspectRatio", preserve_aspectratio.as_str())
        .add(svg::node::Blob::new(svg_data));

    // unwrapping because we know its a valid Svg
    svg_node_to_string(&svg_root).unwrap()
}

/// Convert a [svg::Node] to a String
pub fn svg_node_to_string<N>(node: &N) -> Result<String, anyhow::Error>
where
    N: svg::Node,
{
    let mut document_buffer = Vec::<u8>::new();
    svg::write(&mut document_buffer, node)?;
    Ok(String::from_utf8(document_buffer)?)
}

/// A new random number generator with the pcg64 algorithm.
///
/// Used for seedable, reproducible random numbers.
pub fn new_rng_default_pcg64(seed: Option<u64>) -> rand_pcg::Pcg64 {
    if let Some(seed) = seed {
        rand_pcg::Pcg64::seed_from_u64(seed)
    } else {
        rand_pcg::Pcg64::from_rng(&mut rand::rng())
    }
}

/// Generate a alphanumeric random prefix for Svg Id's to avoid Id collisions.
pub fn svg_random_id_prefix() -> String {
    rand::rng()
        .sample_iter(&rand::distr::Alphanumeric)
        .take(8)
        .map(char::from)
        .collect::<String>()
}

/// Generate a new seed by generating a random value seeded from the old seed using the Pcg algorithm.
pub fn seed_advance(seed: u64) -> u64 {
    let mut rng = rand_pcg::Pcg64::seed_from_u64(seed);
    rng.random()
}
