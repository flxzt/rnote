// Modules
pub mod bitmapimage;
pub mod brushstroke;
pub mod content;
pub mod latex;
pub mod markdown;
pub mod resize;
pub mod shapestroke;
pub mod stroke;
pub mod textstroke;
pub mod vectorimage;

// Imports
use serde::{Deserialize, Serialize};

/// The edges to crop from an image, as fractions of the current image size.
///
/// The fractions are relative to the currently visible image, so repeated
/// cropping accumulates.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default, rename = "crop_edges")]
pub struct CropEdges {
    #[serde(rename = "left")]
    pub left: f64,
    #[serde(rename = "right")]
    pub right: f64,
    #[serde(rename = "top")]
    pub top: f64,
    #[serde(rename = "bottom")]
    pub bottom: f64,
}

impl Default for CropEdges {
    fn default() -> Self {
        Self {
            left: 0.0,
            right: 0.0,
            top: 0.0,
            bottom: 0.0,
        }
    }
}

impl CropEdges {
    pub fn new(left: f64, right: f64, top: f64, bottom: f64) -> Self {
        Self {
            left,
            right,
            top,
            bottom,
        }
    }

    /// Whether the crop keeps at least a sliver of the image on both axes.
    pub fn is_valid(&self) -> bool {
        [self.left, self.right, self.top, self.bottom]
            .iter()
            .all(|edge| edge.is_finite() && *edge >= 0.0)
            && self.left + self.right < 1.0
            && self.top + self.bottom < 1.0
    }
}

// Re-exports
pub use bitmapimage::BitmapImage;
pub use brushstroke::BrushStroke;
pub use content::Content;
pub use resize::Resize;
pub use shapestroke::ShapeStroke;
pub use stroke::Stroke;
pub use textstroke::TextStroke;
pub use vectorimage::VectorImage;
