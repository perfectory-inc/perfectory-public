//! Whether an address read of a paper is one there is, by the data API's search (`GET /v1/search`).
//!
//! It is asked of the building alone: the address up to its road's or lot's number, without a floor, a room or a word of
//! whose it is, as anyone who searches the map types it.

use std::{sync::LazyLock, time::Duration};

use anyhow::Context as _;
use regex::Regex;
use serde::Deserialize;

use super::{values::Values, Field};

/// How long a reading, which nobody waits on at a form, waits for an answer.
const WITHIN: Duration = Duration::from_secs(3);

/// An address up to its building's or lot's number: `예시로123번길 45`, `예시리 산 12-3`, spaces or none, also beside the
/// dash, which the search reads. A floor after it is not a part of it (`예시로 45 -3층`).
static BUILDING: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"^(.*?(?:로|길|동|리|가)\s*(?:지하\s*|산\s*)?\d+(?:\s*[-－‐-―−]\s*\d+)?)(?:[^\d번가층－‐-―−-]|번지|$)",
    )
    .ok()
});

/// The addresses the data API finds.
pub struct AddressBook {
    client: reqwest::Client,
    base: String,
}

#[derive(Deserialize)]
struct Found {
    lots: Vec<Lot>,
}

#[derive(Deserialize)]
struct Lot {
    matched: String,
}

impl AddressBook {
    /// The search at `base`, the data API's name inside the VPC: no access log on the way keeps what is asked.
    ///
    /// # Errors
    /// The HTTP client cannot be built.
    pub fn new(base: &str) -> anyhow::Result<Self> {
        Ok(Self {
            client: reqwest::Client::builder().timeout(WITHIN).build()?,
            base: base.trim_end_matches('/').to_owned(),
        })
    }

    /// Whether there is a parcel at `address`; an address without a number is at none.
    async fn has(&self, address: &str) -> anyhow::Result<bool> {
        let building = BUILDING.as_ref().context("the pattern of a building")?;
        let Some(asked) = building.captures(address) else {
            return Ok(false);
        };
        // Never the error's own text: its URL carries the address.
        let answered = self
            .client
            .get(format!("{}/v1/search", self.base))
            .query(&[("q", &asked[1]), ("limit", "1")])
            .send()
            .await
            .map_err(|error| anyhow::anyhow!("no answer (timeout: {})", error.is_timeout()))?;
        let status = answered.status();
        anyhow::ensure!(status.is_success(), "it answered {status}");
        let found: Found = answered
            .json()
            .await
            .map_err(|_| anyhow::anyhow!("no answer in its shape"))?;
        Ok(found.lots.iter().any(|lot| lot.matched == "exact"))
    }

    /// Marks each address of `values` that is found nowhere as one to be checked. Without an answer none is.
    pub async fn check(&self, values: &mut Values) {
        let read = values.values.iter_mut();
        for value in read.filter(|value| value.field == Field::Address && !value.doubtful) {
            match self.has(&value.text).await {
                Ok(there) => value.doubtful = !there,
                Err(error) => {
                    tracing::warn!(%error, "an address read of a paper was not looked for");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use wiremock::{
        matchers::{method, path, query_param},
        Mock, MockServer, ResponseTemplate,
    };

    use super::{AddressBook, Field, Values, BUILDING};
    use crate::document::values::Value;

    #[test]
    fn only_the_building_is_asked_for() {
        for (address, asked) in [
            (
                "예시도 예시시 예시로 1, 2층 (예시동, 합성타워)",
                Some("예시도 예시시 예시로 1"),
            ),
            (
                "예시시 예시로123번길 45, 2동 301호",
                Some("예시시 예시로123번길 45"),
            ),
            (
                "예시도예시시예시로123번길45,2동3층",
                Some("예시도예시시예시로123번길45"),
            ),
            (
                "예시시 예시동 산 12-3 외 1필지",
                Some("예시시 예시동 산 12-3"),
            ),
            (
                "예시도 예시읍 예시리 123번지",
                Some("예시도 예시읍 예시리 123"),
            ),
            ("예시시 예시로3가 12", Some("예시시 예시로3가 12")),
            ("예시시 예시로 지하 7", Some("예시시 예시로 지하 7")),
            (
                "예시도 예시시 예시로 9 제1동 제3층",
                Some("예시도 예시시 예시로 9"),
            ),
            ("예시시 예시동 63 -10", Some("예시시 예시동 63 -10")),
            ("예시시 예시동 산63－10 외", Some("예시시 예시동 산63－10")),
            ("예시시 예시로 45 -30층", Some("예시시 예시로 45")),
            ("예시도 예시시", None),
        ] {
            let found = BUILDING
                .as_ref()
                .and_then(|building| building.captures(address));
            assert_eq!(found.as_ref().map(|found| &found[1]), asked, "{address}");
        }
    }

    #[tokio::test]
    async fn an_address_found_nowhere_is_to_be_checked_and_one_not_looked_for_is_not(
    ) -> anyhow::Result<()> {
        let server = MockServer::start().await;
        let answers =
            |q: &str, status: u16, lots: serde_json::Value| {
                Mock::given(method("GET"))
                    .and(path("/v1/search"))
                    .and(query_param("q", q))
                    .respond_with(ResponseTemplate::new(status).set_body_json(
                        serde_json::json!({ "query": q, "groups": [], "lots": lots }),
                    ))
            };
        let lot = |matched: &str| serde_json::json!([{ "pnu": "9999900000100010000", "matched": matched }]);
        answers("예시시 예시로 1", 200, lot("exact"))
            .mount(&server)
            .await;
        answers("예시시 예사로 1", 200, lot("similar"))
            .mount(&server)
            .await;
        answers("예시시 예시로 2", 200, serde_json::json!([]))
            .mount(&server)
            .await;
        answers("예시시 예시로 3", 503, serde_json::json!([]))
            .mount(&server)
            .await;
        let book = AddressBook::new(&server.uri())?;
        for (address, doubtful) in [
            ("예시시 예시로 1, 2층", false),
            ("예시시 예사로 1", true),
            ("예시시 예시로 2", true),
            ("예시시 예시로 3", false),
            ("예시시", true),
        ] {
            let mut read = Values {
                values: vec![Value {
                    field: Field::Address,
                    text: address.to_owned(),
                    confidence: Some(99.0),
                    doubtful: false,
                    region: None,
                }],
                ..Values::default()
            };
            book.check(&mut read).await;
            assert_eq!(read.values[0].doubtful, doubtful, "{address}");
        }
        Ok(())
    }
}
