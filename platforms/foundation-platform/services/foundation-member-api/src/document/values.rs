//! What was read of a paper, sealed with its member's key: names, numbers and addresses are in it.

use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{http::PageRegion, Field};
use crate::{papers::reader::Line, vault::Vault};

/// The column a reading's values are sealed to.
const COLUMN: &str = "read_values";

/// One value read.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Value {
    /// What of the paper it is.
    pub field: Field,
    /// As the paper writes it (a date as `YYYY-MM-DD`).
    pub text: String,
    /// The reader's confidence, 0–100, the least of its lines; none of a value that is no line's.
    pub confidence: Option<f32>,
    /// Where it is, all of its lines together.
    pub region: Option<PageRegion>,
}

impl Value {
    /// `text`, read as `field` from the lines `on` of `lines`; none when they name no line.
    #[must_use]
    pub fn on(field: Field, text: String, lines: &[Line], on: &[usize]) -> Option<Self> {
        let mut on = on.iter().filter_map(|at| lines.get(*at));
        let first = on.next()?;
        let (frame, confidence) = on
            .fold((first.frame, first.confidence), |(frame, least), line| {
                (frame.around(line.frame), least.min(line.confidence))
            });
        Some(Self {
            field,
            text,
            confidence: Some(confidence),
            region: Some(PageRegion {
                page: u16::try_from(first.page).unwrap_or(u16::MAX),
                left: frame.left,
                top: frame.top,
                width: frame.width,
                height: frame.height,
            }),
        })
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

    /// The fields whose value (the first, of one with several: a claim's) was read with less confidence than `floor`.
    #[must_use]
    pub fn unsure(&self, floor: f32) -> Vec<Field> {
        let mut seen: Vec<Field> = Vec::new();
        let mut unsure = Vec::new();
        for value in &self.values {
            if seen.contains(&value.field) {
                continue;
            }
            seen.push(value.field);
            if value
                .confidence
                .is_some_and(|confidence| confidence < floor)
            {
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
        member_id: Uuid,
        reading_id: Uuid,
    ) -> anyhow::Result<Vec<u8>> {
        let text = serde_json::to_string(self)?;
        vault.seal(member_id, COLUMN, reading_id, &text).await
    }

    /// Opens what [`Self::seal`] sealed.
    ///
    /// # Errors
    /// The vault cannot open it.
    pub async fn open(
        vault: &dyn Vault,
        member_id: Uuid,
        reading_id: Uuid,
        sealed: &[u8],
    ) -> anyhow::Result<Self> {
        let text = vault.open(member_id, COLUMN, reading_id, sealed).await?;
        serde_json::from_str(&text).context("what was read of a paper is not as it was kept")
    }
}
