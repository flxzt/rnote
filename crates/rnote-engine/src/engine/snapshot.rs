// Imports
use crate::document::{Layout, background};
use crate::engine::import::{SupernoteImportPrefs, XoppImportPrefs};
use crate::fileformats::{FileFormatLoader, rnoteformat, xoppformat};
use crate::image::ImageMemoryFormat;
use crate::store::chrono_comp::StrokeLayer;
use crate::store::{ChronoComponent, StrokeKey};
use crate::strokes::resize::ImageSizeOption;
use crate::strokes::{BitmapImage, BrushStroke, Stroke};
use crate::{Camera, Document, Engine, Image};
use anyhow::{Context, anyhow};
use futures::channel::oneshot;
use p2d::math::Vector2;
use rnote_compose::shapes::Rectangle;
use rnote_compose::style::smooth::LineCap;
use rnote_compose::{Color, PenPath, Style, penpath};
use serde::{Deserialize, Serialize};
use slotmap::{SecondaryMap, SlotMap};
use std::sync::Arc;
use tracing::{error, warn};

/// Trait for types which hold configuration needed for engine snapshots
pub trait Snapshotable {
    fn extract_snapshot_data(&self) -> Self;
}

// An engine snapshot, used when loading/saving the current document from/into a file.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename = "engine_snapshot")]
pub struct EngineSnapshot {
    #[serde(rename = "document")]
    pub document: Document,
    #[serde(rename = "camera")]
    pub camera: Camera,
    #[serde(rename = "stroke_components")]
    pub stroke_components: Arc<SlotMap<StrokeKey, Arc<Stroke>>>,
    #[serde(rename = "chrono_components")]
    pub chrono_components: Arc<SecondaryMap<StrokeKey, Arc<ChronoComponent>>>,
    #[serde(rename = "chrono_counter")]
    pub chrono_counter: u32,
}

impl Default for EngineSnapshot {
    fn default() -> Self {
        Self {
            document: Document::default(),
            camera: Camera::default(),
            stroke_components: Arc::new(SlotMap::with_key()),
            chrono_components: Arc::new(SecondaryMap::new()),
            chrono_counter: 0,
        }
    }
}

impl EngineSnapshot {
    /// Loads a snapshot from the bytes of a .rnote file.
    ///
    /// To import this snapshot into the current engine, use [`Engine::load_snapshot()`].
    pub async fn load_from_rnote_bytes(bytes: Vec<u8>) -> anyhow::Result<Self> {
        let (snapshot_sender, snapshot_receiver) = oneshot::channel::<anyhow::Result<Self>>();

        rayon::spawn(move || {
            let result = || -> anyhow::Result<Self> {
                let rnote_file = rnoteformat::RnoteFile::load_from_bytes(&bytes)
                    .context("loading RnoteFile from bytes failed.")?;
                Ok(ijson::from_value(&rnote_file.engine_snapshot)?)
            };

            if let Err(_data) = snapshot_sender.send(result()) {
                error!(
                    "Sending bytes result to receiver failed while loading rnote bytes in. Receiver already dropped."
                );
            }
        });

        snapshot_receiver.await?
    }

    /// Loads from the bytes of a Xournal++ .xopp file.
    ///
    /// To import this snapshot into the current engine, use [`Engine::load_snapshot()`].
    pub async fn load_from_xopp_bytes(
        bytes: Vec<u8>,
        xopp_import_prefs: XoppImportPrefs,
    ) -> anyhow::Result<Self> {
        let (snapshot_sender, snapshot_receiver) = oneshot::channel::<anyhow::Result<Self>>();

        rayon::spawn(move || {
            let result = || -> anyhow::Result<Self> {
                let xopp_file = xoppformat::XoppFile::load_from_bytes(&bytes)?;

                // Extract the largest width of all pages, add together all heights
                let (doc_width, doc_height) = xopp_file
                    .xopp_root
                    .pages
                    .iter()
                    .map(|page| (page.width, page.height))
                    .fold(
                        (0_f64, 0_f64),
                        |(prev_width, prev_height), (next_width, next_height)| {
                            (prev_width.max(next_width), prev_height + next_height)
                        },
                    );
                let no_pages = xopp_file.xopp_root.pages.len() as u32;

                let mut engine = Engine::default();

                // We convert all values from the hardcoded 72 DPI of Xopp files to the preferred dpi
                engine.document.config.format.set_dpi(xopp_import_prefs.dpi);

                engine.document.x = 0.0;
                engine.document.y = 0.0;
                engine.document.width = crate::utils::convert_value_dpi(
                    doc_width,
                    xoppformat::XoppFile::DPI,
                    xopp_import_prefs.dpi,
                );
                engine.document.height = crate::utils::convert_value_dpi(
                    doc_height,
                    xoppformat::XoppFile::DPI,
                    xopp_import_prefs.dpi,
                );

                engine
                    .document
                    .config
                    .format
                    .set_width(crate::utils::convert_value_dpi(
                        doc_width,
                        xoppformat::XoppFile::DPI,
                        xopp_import_prefs.dpi,
                    ));
                engine
                    .document
                    .config
                    .format
                    .set_height(crate::utils::convert_value_dpi(
                        doc_height / (no_pages as f64),
                        xoppformat::XoppFile::DPI,
                        xopp_import_prefs.dpi,
                    ));

                if let Some(first_page) = xopp_file.xopp_root.pages.first()
                    && let xoppformat::XoppBackgroundType::Solid {
                        color: _color,
                        style: _style,
                    } = &first_page.background.bg_type
                {
                    // Xopp background styles are not compatible with Rnotes, so everything is plain for now
                    engine.document.config.background.pattern = background::PatternStyle::None;
                }

                // Offsetting as rnote has one global coordinate space
                let mut offset = Vector2::ZERO;

                for page in xopp_file.xopp_root.pages.into_iter() {
                    for layers in page.layers.into_iter() {
                        // import strokes
                        for new_xoppstroke in layers.strokes.into_iter() {
                            match Stroke::from_xoppstroke(
                                new_xoppstroke,
                                offset,
                                xopp_import_prefs.dpi,
                            ) {
                                Ok((new_stroke, layer)) => {
                                    engine.store.insert_stroke(new_stroke, Some(layer));
                                }
                                Err(e) => {
                                    error!(
                                        "Creating Stroke from XoppStroke failed while loading Xopp bytess, Err: {e:?}",
                                    );
                                }
                            }
                        }

                        // import images
                        for new_xoppimage in layers.images.into_iter() {
                            match Stroke::from_xoppimage(
                                new_xoppimage,
                                offset,
                                xopp_import_prefs.dpi,
                            ) {
                                Ok(new_image) => {
                                    engine.store.insert_stroke(new_image, None);
                                }
                                Err(e) => {
                                    error!(
                                        "Creating Stroke from XoppImage failed while loading Xopp bytes, Err: {e:?}",
                                    );
                                }
                            }
                        }

                        for new_xopptext in layers.texts.into_iter() {
                            match Stroke::from_xopptext(new_xopptext, offset, xopp_import_prefs.dpi)
                            {
                                Ok(new_text) => {
                                    engine.store.insert_stroke(new_text, None);
                                }
                                Err(e) => {
                                    error!(
                                        "Creating Stroke from XoppText failed while loading Xopp bytes, Err: {e:?}",
                                    );
                                }
                            }
                        }
                    }

                    // Only add to y offset, results in vertical pages
                    offset[1] += crate::utils::convert_value_dpi(
                        page.height,
                        xoppformat::XoppFile::DPI,
                        xopp_import_prefs.dpi,
                    );
                }

                Ok(engine.take_snapshot())
            };

            if snapshot_sender.send(result()).is_err() {
                error!(
                    "Sending result to receiver while loading Xopp bytes failed. Receiver already dropped"
                );
            }
        });

        snapshot_receiver.await?
    }

    /// Loads from the bytes of a Supernote `.note` file.
    ///
    /// To import this snapshot into the current engine, use [`Engine::load_snapshot()`].
    pub async fn load_from_supernote_bytes(
        bytes: Vec<u8>,
        _prefs: SupernoteImportPrefs,
    ) -> anyhow::Result<Self> {
        let (snapshot_sender, snapshot_receiver) = oneshot::channel::<anyhow::Result<Self>>();

        let op = move || -> anyhow::Result<EngineSnapshot> {
            let mut engine = Engine::default();
            let note = supernoteff::note::Note::parse(&bytes).map_err(|err| anyhow!("{err:?}"))?;
            let (page_size, dpi) = match note.header.values.get("APPLY_EQUIPMENT").copied() {
                Some("N5") => (supernoteff::A5X2_SIZE_PX, supernoteff::A5X2_DPI),
                Some("N6") => (supernoteff::A6X2_SIZE_PX, supernoteff::A6X2_DPI),
                _ => {
                    warn!(
                        "Unable to determine Supernote device, falling back to values of A6X2 device."
                    );
                    (supernoteff::A6X2_SIZE_PX, supernoteff::A6X2_DPI)
                }
            };
            let mut page_y = 0.;

            engine.document.config.layout = Layout::FixedSize;
            engine.document.config.format.set_dpi(dpi);
            engine.document.config.format.set_width(page_size.0 as f64);
            engine.document.config.format.set_height(page_size.1 as f64);
            engine.document.config.background.pattern = background::PatternStyle::None;

            for page in note.pages.iter() {
                if let Some((_, background)) = note
                    .backgrounds
                    .iter()
                    .find(|(key, _)| page.style.starts_with(**key))
                {
                    match background {
                        supernoteff::note::Background::RLE(bytes) => {
                            let data: Vec<u8> = supernoteff::decode_run_length_encoded_image(bytes)
                                .into_iter()
                                .flat_map(|b| [b, b, b, 0xff])
                                .collect();
                            let image = Image {
                                data: glib::Bytes::from_owned(data),
                                rectangle: Rectangle::from_corners(
                                    Vector2::new(0., 0.),
                                    Vector2::new(page_size.0 as f64, page_size.1 as f64),
                                ),
                                pixel_width: page_size.0 as u32,
                                pixel_height: page_size.1 as u32,
                                memory_format: ImageMemoryFormat::R8g8b8a8Premultiplied,
                            };
                            let rectangle = Rectangle::from_corners(
                                Vector2::new(0., page_y),
                                Vector2::new(page_size.0 as f64, page_y + page_size.1 as f64),
                            );
                            engine.store.insert_stroke(
                                Stroke::BitmapImage(BitmapImage { image, rectangle }),
                                None,
                            );
                        }
                        supernoteff::note::Background::PNG(bytes) => {
                            let image = BitmapImage::from_image_bytes(
                                bytes,
                                Vector2::new(0., page_y),
                                ImageSizeOption::RespectOriginalSize,
                            )?;
                            engine.store.insert_stroke(Stroke::BitmapImage(image), None);
                        }
                    }
                }

                for trail in page.totalpath.iter().flat_map(|p| p.trails.iter()) {
                    if trail.m_trail_status != 0
                        || !matches!(
                            trail.pen,
                            supernoteff::note::Pen::Calligraphy
                                | supernoteff::note::Pen::Needlepoint
                                | supernoteff::note::Pen::Marker
                                | supernoteff::note::Pen::Ink
                        )
                        || !matches!(
                            trail.predict_name,
                            supernoteff::note::PredictName::Freehand
                                | supernoteff::note::PredictName::StraightLine
                        )
                    {
                        continue;
                    }
                    let width = if matches!(trail.pen, supernoteff::note::Pen::Calligraphy) {
                        (trail.m_thickness as f64 / 100.) * 0.5
                    } else {
                        trail.m_thickness as f64 / 100.
                    };
                    let brightness = trail.color.brightness();
                    let color = Color::new(
                        brightness as f64 / 255.,
                        brightness as f64 / 255.,
                        brightness as f64 / 255.,
                        1.,
                    );
                    let scale = (
                        trail.m_redraw_width as f64 / trail.screen_width as f64,
                        trail.m_redraw_height as f64 / trail.screen_height as f64,
                    );
                    let pressures: Vec<f64> = if trail.pressures.len() == trail.m_points.len()
                        && matches!(trail.pen, supernoteff::note::Pen::Ink)
                    {
                        trail
                            .pressures
                            .iter()
                            .map(|p|
                                // Pressure calculation not yet completely correct
                                (p.0 as f64 / supernoteff::A6X2_PRESSURE_RES as f64).sqrt())
                            .collect()
                    } else {
                        std::iter::repeat_n(1., trail.m_points.len()).collect()
                    };
                    let path =
                        PenPath::try_from_elements(trail.m_points.iter().zip(pressures).map(
                            |(point, pressure)| penpath::Element {
                                pos: Vector2::new(
                                    (trail.screen_width as f64 - point.x as f64) * scale.0,
                                    page_y + point.y as f64 * scale.1,
                                ),
                                pressure,
                            },
                        ));
                    let Some(path) = path else {
                        continue;
                    };
                    let line_cap = if trail.pen == supernoteff::note::Pen::Marker {
                        LineCap::Straight
                    } else {
                        LineCap::Rounded
                    };
                    let layer = if trail.pen == supernoteff::note::Pen::Marker {
                        Some(StrokeLayer::Highlighter)
                    } else {
                        None
                    };
                    let stroke = BrushStroke::from_penpath(
                        path,
                        Style::Smooth(rnote_compose::style::smooth::SmoothOptions {
                            stroke_width: width,
                            stroke_color: Some(color),
                            line_cap,
                            ..Default::default()
                        }),
                    );
                    engine
                        .store
                        .insert_stroke(Stroke::BrushStroke(stroke), layer);
                }

                page_y += page_size.1 as f64;
            }
            drop(note);

            engine.document.x = 0.0;
            engine.document.y = 0.0;
            engine.document.width = page_size.0 as f64;
            engine.document.height = page_y + page_size.1 as f64;

            Ok(engine.take_snapshot())
        };

        rayon::spawn(move || {
            if snapshot_sender.send(op()).is_err() {
                error!(
                    "Sending result to receiver while loading Supernote bytes failed. Receiver already dropped"
                );
            }
        });

        snapshot_receiver.await?
    }
}
