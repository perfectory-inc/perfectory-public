//! What a reader finds on a picture of a page: its words and where each is.

use async_trait::async_trait;
use aws_sdk_textract::{
    primitives::Blob,
    types::{Block, BlockType, Document},
};

/// A word, how sure the reader is of it and where its corners are: its own top left, top right, bottom right and bottom
/// left, as ratios of the page's width and height.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Word {
    /// What it reads.
    pub text: String,
    /// The reader's confidence, 0–100.
    pub confidence: f32,
    /// Its corners, as its letters stand (a page may be held sideways).
    pub corners: [(f32, f32); 4],
}

/// Reads the words of a document.
#[async_trait]
pub trait TextReader: Send + Sync {
    /// The words of `document`, a picture of one page, in no order; `None` when the reader refuses it.
    async fn words(&self, document: &[u8]) -> anyhow::Result<Option<Vec<Word>>>;
}

/// The words among Textract's blocks. Its lines are not taken: how it cuts them changes from photo to photo.
fn words_of(blocks: &[Block]) -> Vec<Word> {
    blocks
        .iter()
        .filter(|block| block.block_type() == Some(&BlockType::Word))
        .filter_map(|block| {
            let polygon = block.geometry()?.polygon();
            let corners: Vec<(f32, f32)> =
                polygon.iter().map(|point| (point.x(), point.y())).collect();
            Some(Word {
                text: block.text()?.to_owned(),
                confidence: block.confidence().unwrap_or_default(),
                corners: corners.try_into().ok()?,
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
    async fn words(&self, document: &[u8]) -> anyhow::Result<Option<Vec<Word>>> {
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
        Ok(Some(words_of(read.blocks())))
    }
}
