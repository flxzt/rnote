//! Loading and saving Rnote's `.rnote` file format
//!
//! Older formats can be added, with the naming scheme `RnoteFileMaj<X>Min<Y>`,
//! where X: semver major, Y: semver minor version.
//!
//! Then [TryFrom] can be implemented to allow conversions and chaining from older to newer versions.

// Modules
pub(crate) mod maj0min13;
pub(crate) mod maj0min15;
pub(crate) mod maj0min5patch8;
pub(crate) mod maj0min5patch9;
pub(crate) mod maj0min6;
pub(crate) mod maj0min9;

// Imports
use self::maj0min5patch8::RnoteFileMaj0Min5Patch8;
use self::maj0min5patch9::RnoteFileMaj0Min5Patch9;
use self::maj0min6::RnoteFileMaj0Min6;
use self::maj0min9::RnoteFileMaj0Min9;
use self::maj0min13::RnoteFileMaj0Min13;
use self::maj0min15::RnoteFileMaj0Min15;

use super::{FileFormatLoader, FileFormatSaver};
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use tracing::debug;

/// Compress bytes with gzip.
fn compress_to_gzip(to_compress: &[u8]) -> Result<Vec<u8>, anyhow::Error> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::<u8>::new(), flate2::Compression::new(5));
    encoder.write_all(to_compress)?;
    Ok(encoder.finish()?)
}

/// Decompress from gzip.
fn decompress_from_gzip(compressed: &[u8]) -> Result<Vec<u8>, anyhow::Error> {
    // Optimization for the gzip format, defined by RFC 1952
    // capacity of the vector defined by the size of the uncompressed data
    // given in little endian format, by the last 4 bytes of "compressed"
    //
    //   ISIZE (Input SIZE)
    //     This contains the size of the original (uncompressed) input data modulo 2^32.
    let mut bytes: Vec<u8> = {
        let mut decompressed_size: [u8; 4] = [0; 4];
        let idx_start = compressed
            .len()
            .checked_sub(4)
            // only happens if the file has less than 4 bytes
            .ok_or_else(|| {
                anyhow::anyhow!("Invalid file")
                    .context("Failed to get the size of the decompressed data")
            })?;
        decompressed_size.copy_from_slice(&compressed[idx_start..]);
        // u32 -> usize to avoid issues on 32-bit architectures
        // also more reasonable since the uncompressed size is given by 4 bytes
        Vec::with_capacity(u32::from_le_bytes(decompressed_size) as usize)
    };

    let mut decoder = flate2::read::MultiGzDecoder::new(compressed);
    decoder.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The rnote file version, deserialized without retaining the document data.
#[derive(Debug, Deserialize)]
struct RnotefileVersion {
    #[serde(rename = "version")]
    version: semver::Version,
}

/// The rnote file wrapper for the current file version.
#[derive(Debug, Deserialize)]
#[serde(rename = "rnotefile_wrapper")]
struct RnotefileCurrentWrapper {
    #[serde(rename = "data")]
    data: RnoteFileMaj0Min15,
}

/// The rnote file wrapper used when upgrading older file versions.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename = "rnotefile_wrapper")]
struct RnotefileWrapper {
    #[serde(rename = "version")]
    version: semver::Version,
    #[serde(rename = "data")]
    data: ijson::IValue,
}

/// The Rnote file in the newest format version.
///
/// This struct exists to allow for upgrading older versions before loading the file in.
pub type RnoteFile = RnoteFileMaj0Min15;

impl RnoteFile {
    pub const SEMVER: &'static str = crate::utils::crate_version();
}

impl FileFormatLoader for RnoteFile {
    fn load_from_bytes(bytes: &[u8]) -> anyhow::Result<Self> {
        let decompressed = decompress_from_gzip(bytes).context("decompressing bytes failed.")?;
        let version = serde_json::from_slice::<RnotefileVersion>(&decompressed)
            .context("deserializing RnotefileVersion from bytes failed.")?
            .version;
        debug!("loading rnote file v'{}'", version);

        // The current file version is deserialized straight into the engine snapshot,
        // without building an intermediate JSON value tree.
        if semver::VersionReq::parse(">=0.15.0")
            .unwrap()
            .matches(&version)
        {
            return serde_json::from_slice::<RnotefileCurrentWrapper>(&decompressed)
                .map(|wrapper| wrapper.data)
                .context("deserializing RnoteFileMaj0Min15 failed.");
        }

        let wrapper = serde_json::from_slice::<RnotefileWrapper>(&decompressed)
            .context("deserializing RnotefileWrapper from bytes failed.")?;

        // Conversions for older file format versions happen here
        if semver::VersionReq::parse(">=0.13.0")
            .unwrap()
            .matches(&wrapper.version)
        {
            ijson::from_value::<RnoteFileMaj0Min13>(&wrapper.data)
                .context("deserializing RnoteFileMaj0Min13 failed.")
                .and_then(RnoteFileMaj0Min15::try_from)
                .context("converting RnoteFileMaj0Min13 to newest file version failed.")
        } else if semver::VersionReq::parse(">=0.9.0")
            .unwrap()
            .matches(&wrapper.version)
        {
            ijson::from_value::<RnoteFileMaj0Min9>(&wrapper.data)
                .context("deserializing RnoteFileMaj0Min9 failed.")
                .and_then(RnoteFileMaj0Min13::try_from)
                .and_then(RnoteFileMaj0Min15::try_from)
                .context("converting RnoteFileMaj0Min9 to newest file version failed.")
        } else if semver::VersionReq::parse(">=0.5.10")
            .unwrap()
            .matches(&wrapper.version)
        {
            ijson::from_value::<RnoteFileMaj0Min6>(&wrapper.data)
                .context("deserializing RnoteFileMaj0Min6 failed.")
                .and_then(RnoteFileMaj0Min9::try_from)
                .and_then(RnoteFileMaj0Min13::try_from)
                .and_then(RnoteFileMaj0Min15::try_from)
                .context("converting RnoteFileMaj0Min6 to newest file version failed.")
        } else if semver::VersionReq::parse(">=0.5.9")
            .unwrap()
            .matches(&wrapper.version)
        {
            ijson::from_value::<RnoteFileMaj0Min5Patch9>(&wrapper.data)
                .context("deserializing RnoteFileMaj0Min5Patch9 failed.")
                .and_then(RnoteFileMaj0Min6::try_from)
                .and_then(RnoteFileMaj0Min9::try_from)
                .and_then(RnoteFileMaj0Min13::try_from)
                .and_then(RnoteFileMaj0Min15::try_from)
                .context("converting RnoteFileMaj0Min5Patch9 to newest file version failed.")
        } else if semver::VersionReq::parse(">=0.5.0")
            .unwrap()
            .matches(&wrapper.version)
        {
            ijson::from_value::<RnoteFileMaj0Min5Patch8>(&wrapper.data)
                .context("deserializing RnoteFileMaj0Min5Patch8 failed")
                .and_then(RnoteFileMaj0Min5Patch9::try_from)
                .and_then(RnoteFileMaj0Min6::try_from)
                .and_then(RnoteFileMaj0Min9::try_from)
                .and_then(RnoteFileMaj0Min13::try_from)
                .and_then(RnoteFileMaj0Min15::try_from)
                .context("converting RnoteFileMaj0Min5Patch8 to newest file version failed.")
        } else {
            Err(anyhow::anyhow!(
                "failed to load rnote file from bytes, unsupported version: {}.",
                wrapper.version
            ))
        }
    }
}

impl FileFormatSaver for RnoteFile {
    fn save_as_bytes(&self, _file_name: &str) -> anyhow::Result<Vec<u8>> {
        #[derive(Serialize)]
        struct RnotefileWrapperRef<'a> {
            version: semver::Version,
            data: &'a RnoteFile,
        }

        let wrapper = RnotefileWrapperRef {
            version: semver::Version::parse(Self::SEMVER).unwrap(),
            data: self,
        };
        let compressed = compress_to_gzip(
            &serde_json::to_vec(&wrapper).context("Serializing RnoteFileWrapper failed.")?,
        )
        .context("compressing bytes failed.")?;

        Ok(compressed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_test_file(relative_path: &str) -> Vec<u8> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../").to_string() + relative_path;
        std::fs::read(&path).unwrap_or_else(|e| panic!("Failed to read {relative_path}: {e:?}"))
    }

    #[test]
    fn load_bundled_files() {
        for relative_path in [
            "misc/file-tests/v0-5-5-test.rnote",
            "misc/file-tests/v0-5-13-test.rnote",
            "misc/file-tests/v0-6-0-test.rnote",
            "misc/file-tests/v0-9-0-test.rnote",
            "misc/file-tests/v0-14-2-test.rnote",
            "misc/file-tests/v0-15-0-test.rnote",
        ] {
            let file = RnoteFile::load_from_bytes(&read_test_file(relative_path))
                .unwrap_or_else(|e| panic!("Failed to load {relative_path}: {e:?}"));
            assert!(
                !file.engine_snapshot.stroke_components.is_empty(),
                "{relative_path} loaded without strokes"
            );
        }
    }

    /// The direct deserialization of the current version must match the previous
    /// deserialization through an intermediate JSON value.
    #[test]
    fn current_format_direct_load_matches_value_load() {
        let bytes = read_test_file("misc/file-tests/v0-15-0-test.rnote");
        let direct = RnoteFile::load_from_bytes(&bytes).unwrap();

        let wrapper =
            serde_json::from_slice::<RnotefileWrapper>(&decompress_from_gzip(&bytes).unwrap())
                .unwrap();
        let via_value: crate::engine::EngineSnapshot = ijson::from_value(
            wrapper
                .data
                .as_object()
                .unwrap()
                .get("engine_snapshot")
                .unwrap(),
        )
        .unwrap();

        assert_eq!(
            serde_json::to_value(&direct.engine_snapshot).unwrap(),
            serde_json::to_value(&via_value).unwrap()
        );
    }

    #[test]
    fn current_format_roundtrip() {
        for relative_path in [
            "misc/file-tests/v0-14-2-test.rnote",
            "misc/file-tests/v0-15-0-test.rnote",
        ] {
            let original = RnoteFile::load_from_bytes(&read_test_file(relative_path)).unwrap();
            let bytes = original.save_as_bytes("test.rnote").unwrap();
            let loaded = RnoteFile::load_from_bytes(&bytes).unwrap();

            assert_eq!(
                serde_json::to_value(&original.engine_snapshot).unwrap(),
                serde_json::to_value(&loaded.engine_snapshot).unwrap(),
                "{relative_path} changed in a save/load roundtrip"
            );
        }
    }
}
