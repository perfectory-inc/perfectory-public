use super::*;
use foundation_shared_kernel::MediaFormat;
use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};

fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([
            u8::try_from(x % 256).unwrap_or(0),
            u8::try_from(y % 256).unwrap_or(0),
            90,
        ])
    });
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 90)
        .write_image(image.as_raw(), width, height, ExtendedColorType::Rgb8)
        .unwrap_or_default();
    out
}

/// The JPEG with an EXIF APP1 segment right after SOI: orientation 6 (rotate 90° clockwise) and
/// a maker string, so a master that kept metadata would carry it.
fn with_exif_orientation_6(jpeg: &[u8]) -> Vec<u8> {
    let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
    tiff.extend_from_slice(&[0, 1]); // one IFD entry
    tiff.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0]); // Orientation SHORT 6
    tiff.extend_from_slice(&[0, 0, 0, 0]); // no next IFD
    tiff.extend_from_slice(b"SYNTHETIC-GPS-MAKER");
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&tiff);
    let length = u16::try_from(payload.len() + 2).unwrap_or(u16::MAX);
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&payload);
    out.extend_from_slice(&jpeg[2..]);
    out
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn encoded(format: image::ImageFormat, width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([
            u8::try_from(x % 256).unwrap_or(0),
            u8::try_from(y % 256).unwrap_or(0),
            40,
        ])
    });
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(image)
        .write_to(&mut Cursor::new(&mut out), format)
        .unwrap_or_default();
    out
}

#[test]
fn the_master_is_upright_and_keeps_no_metadata() -> Result<(), MasterError> {
    let source = with_exif_orientation_6(&jpeg(40, 20));
    assert!(contains(&source, b"SYNTHETIC-GPS-MAKER"));
    let master = display_master(&source, 10_000)?;
    assert_eq!(dimensions(&master), Some((20, 40)), "turned upright");
    assert!(!contains(&master, b"Exif"));
    assert!(!contains(&master, b"SYNTHETIC-GPS-MAKER"));
    Ok(())
}

#[test]
fn refuses_a_source_over_the_pixel_cap_and_bytes_that_are_not_an_image() {
    assert!(matches!(
        display_master(&jpeg(200, 100), 10_000),
        Err(MasterError::TooLarge {
            width: 200,
            height: 100
        })
    ));
    assert!(matches!(
        display_master(b"<html>gone</html>", 10_000),
        Err(MasterError::Decode(_))
    ));
    assert_eq!(dimensions(b"<html>gone</html>"), None);
}

#[test]
fn a_bitmap_and_a_tiff_give_a_lossless_png_master() -> Result<(), MasterError> {
    for format in [image::ImageFormat::Bmp, image::ImageFormat::Tiff] {
        let source = encoded(format, 90, 60);
        assert_eq!(dimensions(&source), Some((90, 60)), "{format:?}");
        let master = display_master(&source, 10_000)?;
        assert_eq!(MediaFormat::sniff(&master), Some(MediaFormat::Png));
        // Lossless: the master's pixels are the source's.
        let pixels = |bytes: &[u8]| image::load_from_memory(bytes).map(|image| image.to_rgb8());
        assert_eq!(pixels(&master)?, pixels(&source)?, "{format:?}");
        // The same pixels give the same bytes, so a re-seen source is a dedup.
        assert_eq!(display_master(&source, 10_000)?, master);
    }
    Ok(())
}

#[test]
fn a_master_over_the_pixel_cap_is_refused() {
    let source = encoded(image::ImageFormat::Bmp, 200, 200);
    assert!(matches!(
        display_master(&source, 10_000),
        Err(MasterError::TooLarge { .. })
    ));
}
