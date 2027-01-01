//! Media (image / document) format detection and content-addressed object keys.
//!
//! A source's photos and attachments are stored once by the hash of their bytes, under one store
//! shared by every parcel source (court auction and public
//! auction). This module is the pure part — magic-byte format detection and the key scheme under the
//! one media store `media/`: `<prefix>/display/sha256/<hash>.<ext>` for what the edge serves,
//! `<prefix>/received/sha256/…` for a received file no screen reads, `<prefix>/received/words/…` for what was read of
//! one, `<prefix>/document/sha256/…` for
//! a court document, `<prefix>/rendition/ladder=<n>/…` for a display ladder — with no I/O. The
//! capture side differs per source (base64 decode for court auction, file-URL download for public
//! auction). The write is a content-addressed write-once object (`put_object` CreateOnly + sha256
//! metadata), NOT a per-object Bronze ledger row; the silver photo table is the reference index. Both
//! sources reuse the format and key defined here.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::object_key::{ObjectKey, ObjectKeyError, ObjectKeyPrefix};

/// A media format recognized from the leading bytes of a payload.
///
/// The photo formats ([`Self::sniff`]) are the ones the parcel sources serve: KAMCO Onbid photos and
/// appraisal attachments, and court-auction photos; a photo payload matching none of them is not
/// stored. The document formats ([`Self::sniff_document`]) are what a notice may be
/// attached as: every attachment is stored, [`Self::Binary`] when no signature names it. BMP and TIFF
/// photos are read but never served: see [`Self::is_served`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaFormat {
    /// JPEG image (`FF D8 FF`).
    Jpeg,
    /// PNG image (`89 50 4E 47 0D 0A 1A 0A`).
    Png,
    /// GIF image (`GIF87a` / `GIF89a`).
    Gif,
    /// PDF document (`%PDF-`), e.g. an appraisal attachment.
    Pdf,
    /// WebP image (`RIFF....WEBP`): a provider's or one of our display renditions.
    Webp,
    /// AVIF image (an ISO-BMFF `ftyp` box of brand `avif`/`avis`): our display renditions.
    Avif,
    /// 한글(HWP) document: HWP 5 (an OLE compound file carrying the `HWP Document File` header) or
    /// HWP 3 (that header at the start). A notice attachment.
    Hwp,
    /// HWPX document: a ZIP whose first entry is `mimetype` = `application/hwp+zip` (KS X 6101).
    Hwpx,
    /// Any other ZIP archive (`PK\x03\x04`).
    Zip,
    /// Windows bitmap (`BM` and a known DIB header size): 공매 photos uploaded as BMP, which the
    /// provider serves as is even at its thumbnail URL (measured 2026-11-11).
    Bmp,
    /// TIFF image (`II*\0` / `MM\0*`): a scanner's raster.
    Tiff,
    /// Bytes no signature names. Only [`Self::sniff_document`] gives it: an attachment is kept
    /// whatever it is, and a later reader decides what it holds.
    Binary,
}

impl MediaFormat {
    /// The canonical lowercase file extension, used in the content-addressed key.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Gif => "gif",
            Self::Pdf => "pdf",
            Self::Webp => "webp",
            Self::Avif => "avif",
            Self::Hwp => "hwp",
            Self::Hwpx => "hwpx",
            Self::Zip => "zip",
            Self::Binary => "bin",
            Self::Bmp => "bmp",
            Self::Tiff => "tif",
        }
    }

    /// The media type to serve the object with.
    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Gif => "image/gif",
            Self::Pdf => "application/pdf",
            Self::Webp => "image/webp",
            Self::Avif => "image/avif",
            Self::Hwp => "application/x-hwp",
            Self::Hwpx => "application/hwp+zip",
            Self::Zip => "application/zip",
            Self::Binary => "application/octet-stream",
            Self::Bmp => "image/bmp",
            Self::Tiff => "image/tiff",
        }
    }

    /// The format a canonical extension names (the inverse of [`Self::extension`]).
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        [
            Self::Jpeg,
            Self::Png,
            Self::Gif,
            Self::Pdf,
            Self::Webp,
            Self::Avif,
            Self::Hwp,
            Self::Hwpx,
            Self::Zip,
            Self::Binary,
            Self::Bmp,
            Self::Tiff,
        ]
        .into_iter()
        .find(|format| format.extension() == extension)
    }

    /// Whether it is a picture a display ladder can be made from: not a document.
    #[must_use]
    pub const fn is_image(self) -> bool {
        matches!(
            self,
            Self::Jpeg | Self::Png | Self::Gif | Self::Webp | Self::Avif | Self::Bmp | Self::Tiff
        )
    }

    /// Whether a photo of this format is stored as received in the served store (`<prefix>/display/sha256/`,
    /// which the edge serves and every screen reads). A raster no screen reads (BMP,
    /// TIFF) is kept as received under [`source_key`] and stands there as its lossless PNG display
    /// master, so no reader downstream ever meets it.
    #[must_use]
    pub const fn is_served(self) -> bool {
        !matches!(self, Self::Bmp | Self::Tiff)
    }

    /// Detects the format from the payload's leading bytes.
    ///
    /// Returns `None` when the bytes match no known format — the provider's declared content type is
    /// not trusted (KAMCO serves expired links as HTML error pages with an image content type), so a
    /// payload that does not begin with a known signature is never stored as media.
    #[must_use]
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            Some(Self::Png)
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Some(Self::Gif)
        } else if bytes.starts_with(b"%PDF-") {
            Some(Self::Pdf)
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            Some(Self::Webp)
        } else if bytes.get(4..8) == Some(b"ftyp")
            && matches!(bytes.get(8..12), Some(b"avif" | b"avis"))
        {
            Some(Self::Avif)
        } else if is_bmp(bytes) {
            Some(Self::Bmp)
        } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
            Some(Self::Tiff)
        } else {
            None
        }
    }

    /// Detects a notice attachment's format; never fails, [`Self::Binary`] when no
    /// signature names it. [`Self::sniff`] is unchanged by it, so a photo source still stores only
    /// what it can show.
    #[must_use]
    pub fn sniff_document(bytes: &[u8]) -> Self {
        Self::sniff_document_head(bytes, contains(bytes, Self::HWP_SIGNATURE))
    }

    /// The HWP file header's signature: an HWP 3 file starts with it, and an HWP 5 file (a CFB
    /// container) holds it in its `FileHeader` stream, wherever the container put that stream.
    pub const HWP_SIGNATURE: &'static [u8] = b"HWP Document File";

    /// [`Self::sniff_document`] of a file seen in pieces, as one spooled to disk while it arrives:
    /// its first bytes (every other signature is a prefix) and whether [`Self::HWP_SIGNATURE`]
    /// appeared anywhere in it.
    #[must_use]
    pub fn sniff_document_head(head: &[u8], has_hwp_signature: bool) -> Self {
        Self::sniff(head).unwrap_or_else(|| Self::sniff_non_photo(head, has_hwp_signature))
    }

    /// The document formats [`Self::sniff`] does not name: HWP, HWPX, ZIP, else [`Self::Binary`].
    fn sniff_non_photo(bytes: &[u8], has_hwp_signature: bool) -> Self {
        const CFB: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        if bytes.starts_with(Self::HWP_SIGNATURE) || (bytes.starts_with(CFB) && has_hwp_signature) {
            Self::Hwp
        } else if bytes.starts_with(b"PK\x03\x04") {
            // OCF packaging (as ODF and EPUB): a stored first entry `mimetype` holding the type.
            if bytes.get(30..38) == Some(b"mimetype")
                && bytes
                    .get(38..)
                    .is_some_and(|rest| rest.starts_with(b"application/hwp+zip"))
            {
                Self::Hwpx
            } else {
                Self::Zip
            }
        } else {
            Self::Binary
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// `BM` alone is two common letters, so a bitmap is also its DIB header's size: one of the header
/// versions Windows defines (`BITMAPCOREHEADER` 12 through `BITMAPV5HEADER` 124).
fn is_bmp(bytes: &[u8]) -> bool {
    bytes.starts_with(b"BM")
        && bytes
            .get(14..18)
            .and_then(|size| <[u8; 4]>::try_from(size).ok())
            .is_some_and(|size| {
                matches!(u32::from_le_bytes(size), 12 | 40 | 52 | 56 | 64 | 108 | 124)
            })
}

/// A lowercase hex SHA-256 digest (exactly 64 characters, `0-9a-f`).
///
/// Content addressing is only deterministic if the digest is canonical, so the key builder takes
/// this validated value rather than a raw string: an uppercase, truncated, or path-like value cannot
/// reach the key scheme.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Sha256Hex(String);

impl Sha256Hex {
    /// Parses a lowercase hex SHA-256 digest.
    ///
    /// # Errors
    /// Returns [`Sha256HexError`] when the value is not exactly 64 lowercase hex characters.
    pub fn parse(raw: &str) -> Result<Self, Sha256HexError> {
        if raw.len() != 64 {
            return Err(Sha256HexError::Length(raw.len()));
        }
        if !raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(Sha256HexError::NotLowercaseHex);
        }
        Ok(Self(raw.to_owned()))
    }

    /// The digest of `bytes`.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        use sha2::{Digest as _, Sha256};
        use std::fmt::Write as _;
        Self(
            Sha256::digest(bytes)
                .iter()
                .fold(String::with_capacity(64), |mut hex, byte| {
                    let _ = write!(hex, "{byte:02x}");
                    hex
                }),
        )
    }

    /// The digest as a lowercase hex string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<Sha256Hex> for String {
    fn from(digest: Sha256Hex) -> Self {
        digest.0
    }
}

/// Validation errors returned while parsing a SHA-256 digest.
#[derive(Debug, Error)]
pub enum Sha256HexError {
    /// Digest was not 64 characters long.
    #[error("sha-256 hex digest must be 64 characters, got {0}")]
    Length(usize),
    /// Digest contained a character outside lowercase hex.
    #[error("sha-256 hex digest must be lowercase hex (0-9a-f)")]
    NotLowercaseHex,
}

/// Builds the content-addressed media object key `<prefix>/display/sha256/<hash>.<ext>`
/// (the form words are the naming registry's), the served store.
///
/// The same bytes always resolve to the same key, so a photo seen in many rounds is stored once.
///
/// # Errors
/// Returns [`ObjectKeyError`] when the composed key is not a valid object key.
pub fn content_addressed_key(
    prefix: &ObjectKeyPrefix,
    hash: &Sha256Hex,
    format: MediaFormat,
) -> Result<ObjectKey, ObjectKeyError> {
    let prefix = prefix.as_str().trim_end_matches('/');
    ObjectKey::parse(&format!(
        "{prefix}/display/sha256/{}.{}",
        hash.as_str(),
        format.extension()
    ))
}

/// The key of a court document: `<prefix>/document/sha256/<hash>.pdf`.
///
/// # Errors
/// Returns [`ObjectKeyError`] when the composed key is not a valid object key.
pub fn document_key(
    prefix: &ObjectKeyPrefix,
    hash: &Sha256Hex,
) -> Result<ObjectKey, ObjectKeyError> {
    let prefix = prefix.as_str().trim_end_matches('/');
    ObjectKey::parse(&format!(
        "{prefix}/document/sha256/{}.{}",
        hash.as_str(),
        MediaFormat::Pdf.extension()
    ))
}

/// The key of a file kept as received, which the edge does not serve: `<prefix>/received/sha256/<hash>.<ext>`.
///
/// A notice's attachment, or a raster no screen reads, whose display master stands for it in
/// `<prefix>/display/`. Kept byte for byte and write-once like every stored file.
///
/// # Errors
/// Returns [`ObjectKeyError`] when the composed key is not a valid object key.
pub fn source_key(
    prefix: &ObjectKeyPrefix,
    hash: &Sha256Hex,
    format: MediaFormat,
) -> Result<ObjectKey, ObjectKeyError> {
    let prefix = prefix.as_str().trim_end_matches('/');
    ObjectKey::parse(&format!(
        "{prefix}/received/sha256/{}.{}",
        hash.as_str(),
        format.extension()
    ))
}

/// Everywhere a received file and what was read of it may be kept. Whoever takes a file away on purpose takes these
/// away, and whoever keeps something new of one names its place here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptOf {
    /// The file as it was received ([`source_key`]).
    pub received: ObjectKey,
    /// Among what the screens read ([`content_addressed_key`]), where a file received before the two were kept apart
    /// may stand alone.
    pub display: ObjectKey,
    /// What every object holding what was read of it starts with: its text is in them ([`words_key`]).
    pub words: String,
}

/// Everywhere the file `hash` names, and what was read of it, may be kept.
///
/// # Errors
/// Returns [`ObjectKeyError`] when a composed key is not a valid object key.
pub fn kept_of(
    prefix: &ObjectKeyPrefix,
    hash: &Sha256Hex,
    format: MediaFormat,
) -> Result<KeptOf, ObjectKeyError> {
    Ok(KeptOf {
        received: source_key(prefix, hash, format)?,
        display: content_addressed_key(prefix, hash, format)?,
        words: words_prefix(prefix, hash),
    })
}

fn words_prefix(prefix: &ObjectKeyPrefix, hash: &Sha256Hex) -> String {
    let prefix = prefix.as_str().trim_end_matches('/');
    format!("{prefix}/received/words/{}/", hash.as_str())
}

/// The key of what was read of the file `hash` names with the version `tools` of the reading tools:
/// `<prefix>/received/words/<hash>/<tools>/<said>.json`, `said` the hash of what it holds.
///
/// Beside the files as received, for it says what they do: the edge serves neither. A later reading adds an object and
/// changes none.
///
/// # Errors
/// Returns [`ObjectKeyError`] when the composed key is not a valid object key.
pub fn words_key(
    prefix: &ObjectKeyPrefix,
    hash: &Sha256Hex,
    tools: &str,
    said: &Sha256Hex,
) -> Result<ObjectKey, ObjectKeyError> {
    ObjectKey::parse(&format!(
        "{}{tools}/{}.json",
        words_prefix(prefix, hash),
        said.as_str()
    ))
}

#[cfg(test)]
mod tests {
    use super::{contains, content_addressed_key, kept_of, words_key, MediaFormat, Sha256Hex};
    use crate::object_key::ObjectKeyPrefix;

    #[test]
    fn sniffs_each_known_format_from_its_signature() {
        assert_eq!(
            MediaFormat::sniff(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00]),
            Some(MediaFormat::Jpeg)
        );
        assert_eq!(
            MediaFormat::sniff(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00]),
            Some(MediaFormat::Png),
        );
        assert_eq!(MediaFormat::sniff(b"GIF89a....."), Some(MediaFormat::Gif));
        assert_eq!(MediaFormat::sniff(b"GIF87a....."), Some(MediaFormat::Gif));
        assert_eq!(MediaFormat::sniff(b"%PDF-1.4 ..."), Some(MediaFormat::Pdf));
        assert_eq!(
            MediaFormat::sniff(b"RIFF\x10\0\0\0WEBPVP8 "),
            Some(MediaFormat::Webp)
        );
        assert_eq!(
            MediaFormat::sniff(b"\0\0\0\x1cftypavif\0\0\0\0"),
            Some(MediaFormat::Avif)
        );
        assert_eq!(MediaFormat::sniff(b"RIFF\x10\0\0\0WAVEfmt "), None);
        // A Windows bitmap: `BM`, its file header, then a BITMAPINFOHEADER (40).
        let mut bmp = b"BM\x36\0\0\0\0\0\0\0\x36\0\0\0".to_vec();
        bmp.extend_from_slice(&40_u32.to_le_bytes());
        assert_eq!(MediaFormat::sniff(&bmp), Some(MediaFormat::Bmp));
        assert_eq!(
            MediaFormat::sniff(b"II*\0\x08\0\0\0"),
            Some(MediaFormat::Tiff)
        );
        assert_eq!(
            MediaFormat::sniff(b"MM\0*\0\0\0\x08"),
            Some(MediaFormat::Tiff)
        );
    }

    #[test]
    fn two_letters_bm_are_not_a_bitmap() {
        assert_eq!(MediaFormat::sniff(b"BM"), None);
        assert_eq!(
            MediaFormat::sniff(b"BMW is a word, not a bitmap header"),
            None
        );
    }

    #[test]
    fn everywhere_a_received_file_is_kept_is_told() -> Result<(), Box<dyn std::error::Error>> {
        let (hash, said) = (Sha256Hex::of(b"paper"), Sha256Hex::of(b"what it says"));
        let prefix = ObjectKeyPrefix::parse("media")?;
        let kept = kept_of(&prefix, &hash, MediaFormat::Pdf)?;
        let told = [kept.received.as_str(), kept.display.as_str(), &kept.words];
        assert!(words_key(&prefix, &hash, "words.v9", &said)?
            .as_str()
            .starts_with(told[2]));
        // The naming registry's forms of a file received, and of what is made of it under the same name.
        let naming: serde_json::Value =
            serde_json::from_str(include_str!("../../../jobs/platform.definition.json"))?;
        let forms = naming["artifacts"]
            ["platforms/foundation-platform/config/naming.contract.json"]["areas"]["media"]
            ["forms"]
            .as_object()
            .ok_or("the registry names no form of media")?;
        let received: Vec<String> = forms
            .iter()
            .filter(|(form, _)| ["display", "received", "words"].contains(&form.as_str()))
            .filter_map(|(_, form)| form.as_str())
            .map(|form| {
                form.replace("{sha256}", hash.as_str())
                    .replace("{extension}", "pdf")
            })
            .collect();
        assert_eq!(received.len(), told.len());
        let under_received = forms
            .values()
            .filter_map(serde_json::Value::as_str)
            .filter(|form| form.starts_with("media/received/"))
            .count();
        assert_eq!(under_received, 2, "a new place of what was received");
        for key in received {
            assert!(told.iter().any(|told| key.starts_with(told)), "{key}");
        }
        Ok(())
    }

    #[test]
    fn only_bmp_and_tiff_are_kept_out_of_the_served_store() -> Result<(), Box<dyn std::error::Error>>
    {
        for format in [
            MediaFormat::Jpeg,
            MediaFormat::Png,
            MediaFormat::Gif,
            MediaFormat::Pdf,
            MediaFormat::Webp,
            MediaFormat::Avif,
        ] {
            assert!(format.is_served(), "{format:?}");
        }
        for format in [MediaFormat::Bmp, MediaFormat::Tiff] {
            assert!(!format.is_served() && format.is_image(), "{format:?}");
            assert_eq!(
                MediaFormat::from_extension(format.extension()),
                Some(format)
            );
        }
        let hash = Sha256Hex::of(b"bitmap");
        assert_eq!(
            super::source_key(&ObjectKeyPrefix::parse("media")?, &hash, MediaFormat::Bmp)?.as_str(),
            format!("media/received/sha256/{}.bmp", hash.as_str())
        );
        Ok(())
    }

    #[test]
    fn names_a_document_by_its_hash() -> Result<(), Box<dyn std::error::Error>> {
        let prefix = ObjectKeyPrefix::parse("media")?;
        let source = Sha256Hex::of(b"source");
        assert_eq!(source, Sha256Hex::parse(source.as_str())?);
        assert_eq!(
            super::document_key(&prefix, &source)?.as_str(),
            format!("media/document/sha256/{}.pdf", source.as_str())
        );
        for format in [
            MediaFormat::Jpeg,
            MediaFormat::Webp,
            MediaFormat::Avif,
            MediaFormat::Pdf,
        ] {
            assert_eq!(
                MediaFormat::from_extension(format.extension()),
                Some(format)
            );
        }
        assert!(!MediaFormat::Pdf.is_image());
        Ok(())
    }

    #[test]
    fn sniffs_every_notice_attachment_and_keeps_photo_sniffing_as_it_was() {
        let mut hwp_five = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        hwp_five.extend_from_slice(&[0; 600]);
        hwp_five.extend_from_slice(b"HWP Document File\0\0");
        let mut hwpx = b"PK\x03\x04".to_vec();
        hwpx.extend_from_slice(&[0; 26]);
        hwpx.extend_from_slice(b"mimetypeapplication/hwp+zipPK");
        let mut xls = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        xls.extend_from_slice(b"Workbook");
        let cases: [(&[u8], MediaFormat); 7] = [
            (&hwp_five, MediaFormat::Hwp),
            (b"HWP Document File V3.00 \x1a\x01\x02", MediaFormat::Hwp),
            (&hwpx, MediaFormat::Hwpx),
            (b"PK\x03\x04\x14\0\0\0word/document.xml", MediaFormat::Zip),
            (b"%PDF-1.7", MediaFormat::Pdf),
            (&xls, MediaFormat::Binary),
            (b"", MediaFormat::Binary),
        ];
        // A spooled file is sniffed from its head: an HWP 5 container whose header stream lies past
        // the head is HWP when the spool saw the signature go by.
        assert_eq!(
            MediaFormat::sniff_document_head(&xls, true),
            MediaFormat::Hwp
        );
        assert_eq!(
            MediaFormat::sniff_document_head(&xls, false),
            MediaFormat::Binary
        );
        for (bytes, expected) in cases {
            assert_eq!(MediaFormat::sniff_document(bytes), expected);
            assert_eq!(
                MediaFormat::sniff_document_head(
                    bytes,
                    contains(bytes, MediaFormat::HWP_SIGNATURE)
                ),
                expected
            );
            // A photo source never stores a document it cannot show (the screens' schemas list
            // jpg/png/gif/pdf only): the photo sniff does not see these formats.
            if !matches!(expected, MediaFormat::Pdf) {
                assert_eq!(MediaFormat::sniff(bytes), None);
            }
            assert_eq!(
                MediaFormat::from_extension(expected.extension()),
                Some(expected)
            );
            assert!(!expected.is_image());
        }
    }

    #[test]
    fn rejects_unknown_or_empty_bytes_as_media() {
        assert_eq!(MediaFormat::sniff(b"<html>not an image</html>"), None);
        assert_eq!(MediaFormat::sniff(&[]), None);
        // A truthful content type would say image/jpeg, but the bytes are not a JPEG.
        assert_eq!(MediaFormat::sniff(&[0x00, 0xD8, 0xFF]), None);
    }

    #[test]
    fn maps_format_to_extension_and_content_type() {
        assert_eq!(MediaFormat::Jpeg.extension(), "jpg");
        assert_eq!(MediaFormat::Pdf.extension(), "pdf");
        assert_eq!(MediaFormat::Png.content_type(), "image/png");
        assert_eq!(MediaFormat::Pdf.content_type(), "application/pdf");
    }

    #[test]
    fn parses_only_canonical_lowercase_hex_digests() {
        let good = "a".repeat(64);
        assert!(Sha256Hex::parse(&good).is_ok());
        assert!(
            Sha256Hex::parse(&"A".repeat(64)).is_err(),
            "uppercase is not canonical"
        );
        assert!(Sha256Hex::parse(&"a".repeat(63)).is_err(), "too short");
        assert!(Sha256Hex::parse(&"a".repeat(65)).is_err(), "too long");
        assert!(Sha256Hex::parse(&"g".repeat(64)).is_err(), "non-hex");
    }

    #[test]
    fn builds_the_content_addressed_key_once_per_content() {
        let h = "0123456789abcdef".repeat(4); // 64 hex chars
        let key = ObjectKeyPrefix::parse("media")
            .ok()
            .zip(Sha256Hex::parse(&h).ok())
            .and_then(|(prefix, hash)| {
                content_addressed_key(&prefix, &hash, MediaFormat::Jpeg).ok()
            })
            .map(|k| k.as_str().to_owned());
        assert_eq!(key, Some(format!("media/display/sha256/{h}.jpg")));
    }

    #[test]
    fn a_trailing_slash_on_the_prefix_does_not_double() {
        let h = "0123456789abcdef".repeat(4);
        let key = ObjectKeyPrefix::parse("media/")
            .ok()
            .zip(Sha256Hex::parse(&h).ok())
            .and_then(|(prefix, hash)| content_addressed_key(&prefix, &hash, MediaFormat::Pdf).ok())
            .map(|k| k.as_str().to_owned());
        assert_eq!(key, Some(format!("media/display/sha256/{h}.pdf")));
    }
}
