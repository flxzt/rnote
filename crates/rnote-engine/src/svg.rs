// Imports
use crate::{Drawable, Image};
use anyhow::Context;
use once_cell::sync::Lazy;
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use rand::prelude::RngExt;
use std::sync::Arc;
use vello_cpu::RenderContext;

/// Matches when a XML header is present
const XML_HEADER_REGEX: &str = r"<\?xml[^\?>]*\?>";

/// Usvg font database
pub static USVG_FONTDB: Lazy<Arc<usvg::fontdb::Database>> = Lazy::new(|| {
    let mut db = usvg::fontdb::Database::new();
    db.load_system_fonts();
    Arc::new(db)
});

/// A Svg image.
#[derive(Debug, Clone)]
pub struct Svg {
    /// SVG text.
    text: String,
    /// Size at which the SVG will be drawn.
    size: Vector2,
}

impl Drawable for Svg {
    fn pos(&self) -> Vector2 {
        Vector2::ZERO
    }

    fn extents(&self) -> Vector2 {
        self.size
    }

    fn draw(&self, cx: &mut RenderContext, image_scale: f64) -> anyhow::Result<()> {
        let surface_width = (self.size.x * image_scale).round() as u32;
        let surface_height = (self.size.y * image_scale).round() as u32;
        let surface = cairo::ImageSurface::create(
                cairo::Format::ARgb32,
                surface_width as i32,
                surface_height as i32,
            )
            .map_err(|e| {
                anyhow::anyhow!(
                    "creating ImageSurface with dimensions ({surface_width}, {surface_height}) failed, Err: {e:?}"
                )
            })?;

        // Context in new scope, else accessing the surface data fails with a borrow error
        {
            let svg_doc = self.as_svg_document();
            let cairo_cx =
                cairo::Context::new(&surface).context("rreating cairo context failed.")?;
            let stream =
                gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(svg_doc.into_bytes()));
            let handle = rsvg::Loader::new()
                .with_unlimited_size(true)
                .read_stream::<gio::MemoryInputStream, gio::File, gio::Cancellable>(
                    &stream, None, None,
                )
                .context("reading stream to rsvg loader failed.")?;
            let renderer = rsvg::CairoRenderer::new(&handle);
            cairo_cx.scale(
                surface_width as f64 / self.size.x,
                surface_height as f64 / self.size.y,
            );
            renderer
                .render_document(
                    &cairo_cx,
                    &cairo::Rectangle::new(0., 0., self.size.x, self.size.y),
                )
                .context("rendering rsvg document failed")?;
        }

        Image::try_from_cairo_surface_argb(surface, Aabb::new(Vector2::ZERO, self.size))?
            .draw(cx, image_scale)
    }

    /// `image_scale` does not have any meaning here, as the content is vector-based.
    fn draw_to_cairo(&self, cx: &cairo::Context, _image_scale: f64) -> anyhow::Result<()> {
        let svg_doc = self.as_svg_document();
        let stream =
            gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(svg_doc.into_bytes()));
        let handle = rsvg::Loader::new()
            .with_unlimited_size(true)
            .read_stream(&stream, None::<&gio::File>, None::<&gio::Cancellable>)
            .context("reading stream to rsvg loader failed")?;
        let renderer = rsvg::CairoRenderer::new(&handle);
        renderer
            .render_document(cx, &cairo::Rectangle::new(0., 0., self.size.x, self.size.y))
            .context("rendering rsvg document failed")
    }
}

impl Svg {
    pub const MIME_TYPE: &'static str = "image/svg+xml";

    pub fn new(text: String, size: Vector2) -> Self {
        let size = size.abs();
        let text = remove_xml_header(&text);
        Self { text, size }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn size(&self) -> Vector2 {
        self.size
    }

    pub fn extend_text(&mut self, text: &str) {
        self.text.push_str(text);
    }

    /// Generate an SVG through cairo's SvgSurface.
    ///
    /// Because cairo only draws elements with positive coordinates, make sure to apply translations in the drawing
    /// function if necessary.
    pub fn gen_with_cairo<F>(draw_func: F, size: Vector2) -> anyhow::Result<Self>
    where
        F: FnOnce(&cairo::Context) -> anyhow::Result<()>,
    {
        let size = size.abs();
        let mut svg_surface = cairo::SvgSurface::for_stream(size.x, size.y, Vec::new())
            .context("Creating svg surface with dimensions ({width}, {height}) failed")?;
        svg_surface.set_document_unit(cairo::SvgUnit::Px);

        {
            let cairo_cx = cairo::Context::new(&svg_surface)?;
            // apply the draw function
            draw_func(&cairo_cx)?;
        }

        let data = *svg_surface
            .finish_output_stream()
            .map_err(|e| anyhow::anyhow!("Finishing Svg surface output stream failed, Err: {e:?}"))?
            .downcast::<Vec<u8>>()
            .map_err(|e| anyhow::anyhow!("Downcasting Svg surface content failed, Err: {e:?}"))?;
        let text = remove_xml_header(&String::from_utf8(data)?);

        Ok(Self { text, size })
    }

    /// Simplify the Svg by passing it through [usvg].
    ///
    /// Also moves the bounds to mins: [0., 0.], maxs: extents
    pub fn simplify(&mut self) -> anyhow::Result<()> {
        const COORDINATES_PREC: u8 = 3;
        const TRANSFORMS_PREC: u8 = 8;

        let xml_options = usvg::WriteOptions {
            id_prefix: Some(svg_random_id_prefix()),
            preserve_text: true,
            coordinates_precision: COORDINATES_PREC,
            transforms_precision: TRANSFORMS_PREC,
            use_single_quote: false,
            indent: xmlwriter::Indent::None,
            attributes_indent: xmlwriter::Indent::None,
        };
        let text = wrap_svg_root(self.text.clone(), Some(self.size), None);
        let usvg_tree = usvg::Tree::from_str(
            &text,
            &usvg::Options {
                fontdb: Arc::clone(&USVG_FONTDB),
                image_href_resolver: usvg::ImageHrefResolver {
                    resolve_string: Box::new(|_, _| None),
                    ..Default::default()
                },
                ..Default::default()
            },
        )?;

        // usvg writes a complete document, but Svg.text is a fragment
        self.text = remove_svg_root(&usvg_tree.to_string(&xml_options));

        Ok(())
    }

    /// Returns a complete SVG document, including XML header and a top-level SVG root element that imposes a size.
    pub fn as_svg_document(&self) -> String {
        add_xml_header(&wrap_svg_root(self.text.clone(), Some(self.size), None))
    }

    /// Render itself as bitmap image.
    pub fn render_as_image(&self, image_scale: f64) -> Result<Image, anyhow::Error> {
        Image::gen_with_vello(
            |cx| self.draw(cx, image_scale),
            Aabb::new(Vector2::ZERO, self.size),
            image_scale,
        )
    }
}

/// Write a [svg::Node] as a String.
pub fn svg_node_to_string<N>(node: &N) -> Result<String, anyhow::Error>
where
    N: svg::Node,
{
    let mut document_buffer = Vec::<u8>::new();
    svg::write(&mut document_buffer, node)?;
    Ok(String::from_utf8(document_buffer)?)
}

/// Generate a alphanumeric random prefix for SVG ID's to avoid ID collisions.
pub fn svg_random_id_prefix() -> String {
    rand::rng()
        .sample_iter(&rand::distr::Alphanumeric)
        .take(8)
        .map(char::from)
        .collect::<String>()
}

/// Prepend a XML header to the supplied SVG string
fn add_xml_header(svg_text: &str) -> String {
    let re = regex::Regex::new(XML_HEADER_REGEX).unwrap();
    if !re.is_match(svg_text) {
        String::from(r#"<?xml version="1.0" standalone="no"?>"#) + "\n" + svg_text
    } else {
        String::from(svg_text)
    }
}

/// Remove the XML header from the supplied SVG string, if present.
fn remove_xml_header(svg_text: &str) -> String {
    let re = regex::Regex::new(XML_HEADER_REGEX).unwrap();
    String::from(re.replace_all(svg_text, ""))
}

/// Remove the root `<svg>..</svg>` element from a SVG string, leaving only its content.
/// Returns the (header-free) input unchanged if it does not contain a `<svg>..</svg>` root element.
fn remove_svg_root(svg_text: &str) -> String {
    let svg = remove_xml_header(svg_text);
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

/// Wrap a `<svg>..</svg>` root element around the supplied SVG string.
fn wrap_svg_root(svg_text: String, size: Option<Vector2>, viewbox: Option<Aabb>) -> String {
    let (width, height) = if let Some(size) = size {
        let width = format!("{:.3}", size.x);
        let height = format!("{:.3}", size.y);
        (width, height)
    } else {
        (String::from("100%"), String::from("100%"))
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
    let svg_root = svg::node::element::SVG::new()
        .set("xmlns", "http://www.w3.org/2000/svg")
        .set("xmlns:svg", "http://www.w3.org/2000/svg")
        .set("xmlns:xlink", "http://www.w3.org/1999/xlink")
        .set("width", width.as_str())
        .set("height", height.as_str())
        .set("viewBox", viewbox.as_str())
        .set("preserveAspectRatio", "none")
        .add(svg::node::Blob::new(svg_text));
    // Can't panic because we know its a valid SVG.
    svg_node_to_string(&svg_root).unwrap()
}
