//! What a reader finds on a picture of a page: lines of text, their words and where each is.

use std::collections::BTreeMap;

use async_trait::async_trait;
use aws_sdk_textract::{
    primitives::Blob,
    types::{Block, BlockType, Document, Geometry},
};

/// Where a line is on its page: ratios of the page's width and height, from its upper-left corner (Textract
/// `BoundingBox`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Frame {
    /// From the page's left edge.
    pub left: f32,
    /// From the page's top edge.
    pub top: f32,
    /// Its width.
    pub width: f32,
    /// Its height.
    pub height: f32,
}

impl Frame {
    /// The box around this one and `other`; this one as it is when `other` is none.
    #[must_use]
    pub fn around(self, other: Self) -> Self {
        let (left, top) = (self.left.min(other.left), self.top.min(other.top));
        let right = (self.left + self.width).max(other.left + other.width);
        let bottom = (self.top + self.height).max(other.top + other.height);
        Self {
            left,
            top,
            width: right - left,
            height: bottom - top,
        }
    }
}

/// A line of text a reader found, where it is and how sure the reader is of it (0–100).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    /// What it reads.
    pub text: String,
    /// The reader's confidence, 0–100.
    pub confidence: f32,
    /// Its box.
    pub frame: Frame,
    /// Its page, from 1 (0 when the reader names none).
    pub page: u32,
    /// Its words, in order; none where the reader tells none apart.
    pub words: Vec<Word>,
}

/// A word of a line and where its corners are: its own top left, top right, bottom right and bottom left, as ratios of
/// the page's width and height.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Word {
    /// What it reads.
    pub text: String,
    /// Its corners, as its letters stand (a page may be held sideways).
    pub corners: [(f32, f32); 4],
}

impl AsRef<str> for Line {
    fn as_ref(&self) -> &str {
        &self.text
    }
}

/// Reads the lines of text in a document.
#[async_trait]
pub trait TextReader: Send + Sync {
    /// The lines of `document`, a picture of one page, top to bottom; `None` when the reader refuses it.
    async fn lines(&self, document: &[u8]) -> anyhow::Result<Option<Vec<Line>>>;
}

/// Where `block`'s own corners are, its top left first.
fn corners_of(block: &Block) -> Option<[(f32, f32); 4]> {
    let polygon = block.geometry()?.polygon();
    let corners: Vec<(f32, f32)> = polygon.iter().map(|point| (point.x(), point.y())).collect();
    corners.try_into().ok()
}

/// The lines among Textract's blocks, each with its words.
fn lines_of(blocks: &[Block]) -> Vec<Line> {
    let words: BTreeMap<&str, &Block> = blocks
        .iter()
        .filter(|block| block.block_type() == Some(&BlockType::Word))
        .filter_map(|block| Some((block.id()?, block)))
        .collect();
    blocks
        .iter()
        .filter(|block| block.block_type() == Some(&BlockType::Line))
        .filter_map(|block| {
            Some(Line {
                text: block.text()?.to_owned(),
                confidence: block.confidence().unwrap_or_default(),
                frame: block
                    .geometry()
                    .and_then(Geometry::bounding_box)
                    .map(|frame| Frame {
                        left: frame.left(),
                        top: frame.top(),
                        width: frame.width(),
                        height: frame.height(),
                    })
                    .unwrap_or_default(),
                page: 1,
                words: block
                    .relationships()
                    .iter()
                    .flat_map(aws_sdk_textract::types::Relationship::ids)
                    .filter_map(|id| {
                        let word = words.get(id.as_str())?;
                        Some(Word {
                            text: word.text()?.to_owned(),
                            corners: corners_of(word)?,
                        })
                    })
                    .collect(),
            })
        })
        .collect()
}

/// Amazon Textract's `DetectDocumentText`, with the task's credentials.
pub struct Textract(aws_sdk_textract::Client);

impl Textract {
    /// Textract in the task's region.
    pub async fn new() -> Self {
        // Textract takes about a page a second of an account: a page refused for that is sent again, a little later.
        let config = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .retry_config(aws_config::retry::RetryConfig::standard().with_max_attempts(6))
            .load()
            .await;
        Self(aws_sdk_textract::Client::new(&config))
    }
}

#[async_trait]
impl TextReader for Textract {
    async fn lines(&self, document: &[u8]) -> anyhow::Result<Option<Vec<Line>>> {
        let sent = self
            .0
            .detect_document_text()
            .document(Document::builder().bytes(Blob::new(document)).build())
            .send()
            .await;
        let read = match sent {
            Ok(read) => read,
            Err(error)
                if error.as_service_error().is_some_and(|refused| {
                    refused.is_bad_document_exception()
                        || refused.is_unsupported_document_exception()
                        || refused.is_document_too_large_exception()
                        || refused.is_invalid_parameter_exception()
                }) =>
            {
                return Ok(None);
            }
            Err(error) => {
                return Err(anyhow::Error::new(error).context("Textract did not read a page"))
            }
        };
        Ok(Some(lines_of(read.blocks())))
    }
}
