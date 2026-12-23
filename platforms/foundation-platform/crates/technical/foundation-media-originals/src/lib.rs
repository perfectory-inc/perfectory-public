//! What the media store does to a received image before it is served.
//!
//! [`dimensions`] reads the pixel size a file declares without decoding it. [`display_master`]
//! decodes a raster no screen and no edge transformation reads (BMP, TIFF), turns it upright by the
//! EXIF orientation, and writes its lossless PNG master; the master is built from decoded pixels
//! only, so no EXIF, GPS or other metadata of the source reaches it. A photo's display sizes are made
//! at the edge when it is viewed, so nothing here encodes AVIF or WebP. The codecs
//! are the `image` crate's; this crate writes no codec of its own.

use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageReader, Limits};

/// Why a received image gave no display master.
#[derive(Debug, thiserror::Error)]
pub enum MasterError {
    /// The bytes are not an image this crate decodes, or are broken.
    #[error("the source does not decode: {0}")]
    Decode(#[from] image::ImageError),
    /// The source declares more pixels than the store's cap.
    #[error("the source is {width}x{height}, more pixels than the cap allows")]
    TooLarge {
        /// Its declared width.
        width: u32,
        /// Its declared height.
        height: u32,
    },
    /// The PNG encoder refused the pixels.
    #[error("the png encoder failed: {0}")]
    Encode(String),
}

/// The pixel size an image file declares in its header, without decoding it; `None` when the bytes
/// are not an image this crate reads. The provider-rule monitor reads it.
#[must_use]
pub fn dimensions(source: &[u8]) -> Option<(u32, u32)> {
    ImageReader::new(Cursor::new(source))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

/// The lossless PNG that stands in the served store for a raster no screen reads.
///
/// The source's pixels (BMP, TIFF) turned upright, nothing else, so every screen sees the same
/// picture the provider gave. Encoded by the `image` crate's PNG encoder at its defaults, so the
/// same pixels give the same bytes and a re-seen source is a dedup.
///
/// # Errors
/// [`MasterError`] when the source does not decode, is over `max_source_pixels`, or the encoder
/// fails.
pub fn display_master(source: &[u8], max_source_pixels: u64) -> Result<Vec<u8>, MasterError> {
    let image = upright(source, max_source_pixels)?;
    let mut out = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|error| MasterError::Encode(error.to_string()))?;
    Ok(out)
}

/// The pixels of a received image, turned upright by its EXIF orientation.
///
/// # Errors
/// [`MasterError`] when the source does not decode or is over `max_pixels`.
pub fn upright(source: &[u8], max_pixels: u64) -> Result<DynamicImage, MasterError> {
    let mut reader = ImageReader::new(Cursor::new(source))
        .with_guessed_format()
        .map_err(image::ImageError::IoError)?;
    let mut limits = Limits::default();
    // The decoder's own allocation cap: the pixel cap at 4 bytes a pixel, plus headroom.
    limits.max_alloc = Some(max_pixels.saturating_mul(4).saturating_add(64 << 20));
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > max_pixels {
        return Err(MasterError::TooLarge { width, height });
    }
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

#[cfg(test)]
mod tests;
