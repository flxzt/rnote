// Imports
use rand::{RngExt, SeedableRng};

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

/// Generate a new seed by generating a random value seeded from the old seed using the Pcg algorithm.
pub fn seed_advance(seed: u64) -> u64 {
    let mut rng = rand_pcg::Pcg64::seed_from_u64(seed);
    rng.random()
}

/// Converts RGBA8 pixels to the pixel layout of a cairo `ARgb32` surface.
///
/// See [convert_pixmap_argb_to_rgba] for the layout.
pub fn convert_pixmap_rgba_to_cairo_argb(mut bytes: Vec<u8>) -> Vec<u8> {
    for px in bytes.as_chunks_mut::<4>().0 {
        let [red, green, blue, alpha] = *px;
        *px = u32::from_be_bytes([alpha, red, green, blue]).to_ne_bytes();
    }
    bytes
}
