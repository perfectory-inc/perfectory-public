//! What was read of a paper, sealed with its member's key: names, numbers and addresses are in it.

use anyhow::Context as _;
use foundation_shared_kernel::{DocumentReadingId, MemberId};
use serde::{Deserialize, Serialize};

use super::{http::PageRegion, Field};
use crate::{papers::reader::Word, vault::Vault};

/// The column a reading's values are sealed to.
const COLUMN: &str = "read_values";

/// One value read.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Value {
    /// What of the paper it is.
    pub field: Field,
    /// As the paper writes it (a date as `YYYY-MM-DD`).
    pub text: String,
    /// The reader's confidence, 0–100, the least of its words; none of a value read from none.
    pub confidence: Option<f32>,
    /// What is known of such a value says it may be wrong: it is to be checked against the picture.
    #[serde(default)]
    pub doubtful: bool,
    /// Where it is, all of its words together.
    pub region: Option<PageRegion>,
}

impl Value {
    /// `text`, read as `field` from `words` of the page `page`; none when there are none.
    #[must_use]
    pub fn on<'a>(
        field: Field,
        text: String,
        page: u16,
        words: impl Iterator<Item = &'a Word>,
        doubtful: bool,
    ) -> Option<Self> {
        let mut confidence: Option<f32> = None;
        let (mut left, mut top, mut right, mut bottom) = (1.0_f32, 1.0_f32, 0.0_f32, 0.0_f32);
        for word in words {
            confidence = Some(confidence.map_or(word.confidence, |sure| sure.min(word.confidence)));
            for (x, y) in word.corners {
                (left, right) = (left.min(x), right.max(x));
                (top, bottom) = (top.min(y), bottom.max(y));
            }
        }
        Some(Self {
            field,
            text,
            confidence: Some(confidence?),
            doubtful,
            region: Some(PageRegion {
                page,
                left,
                top,
                width: right - left,
                height: bottom - top,
            }),
        })
    }

    /// Whether it is to be checked against the picture: doubtful, or read with less confidence than `floor`.
    #[must_use]
    pub fn is_unsure(&self, floor: f32) -> bool {
        self.doubtful || self.confidence.is_some_and(|sure| sure < floor)
    }
}

/// Everything read of a paper.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Values {
    /// Each value, in the order read.
    pub values: Vec<Value>,
    /// A certificate says there are more 대표 than it names (`외 1명`).
    #[serde(default)]
    pub representatives_missing: bool,
}

impl Values {
    /// What was read of `field`.
    pub fn of(&self, field: Field) -> impl Iterator<Item = &str> {
        self.values
            .iter()
            .filter(move |value| value.field == field)
            .map(|value| value.text.as_str())
    }

    /// The fields whose value (the first, of one with several: a claim's) is unsure below `floor`.
    #[must_use]
    pub fn unsure(&self, floor: f32) -> Vec<Field> {
        let mut seen: Vec<Field> = Vec::new();
        let mut unsure = Vec::new();
        for value in &self.values {
            if seen.contains(&value.field) {
                continue;
            }
            seen.push(value.field);
            if value.is_unsure(floor) {
                unsure.push(value.field);
            }
        }
        unsure
    }

    /// Seals it for the reading `reading_id` of a paper of `member_id`.
    ///
    /// # Errors
    /// The vault cannot seal it.
    pub async fn seal(
        &self,
        vault: &dyn Vault,
        member_id: MemberId,
        reading_id: DocumentReadingId,
    ) -> anyhow::Result<Vec<u8>> {
        let text = serde_json::to_string(self)?;
        vault
            .seal(member_id, COLUMN, reading_id.as_uuid(), &text)
            .await
    }

    /// Opens what [`Self::seal`] sealed.
    ///
    /// # Errors
    /// The vault cannot open it.
    pub async fn open(
        vault: &dyn Vault,
        member_id: MemberId,
        reading_id: DocumentReadingId,
        sealed: &[u8],
    ) -> anyhow::Result<Self> {
        let text = vault
            .open(member_id, COLUMN, reading_id.as_uuid(), sealed)
            .await?;
        serde_json::from_str(&text).context("what was read of a paper is not as it was kept")
    }
}
