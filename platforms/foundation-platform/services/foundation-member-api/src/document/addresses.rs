//! Whether an address is one there is and where, by the data API's search (`GET /v1/search`).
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
    pnu: String,
    place_id: String,
    /// Its address by the names of today, from its 시도.
    label: String,
    matched: String,
}

/// Where an address is.
#[derive(Debug, PartialEq, Eq)]
pub struct Whereabouts {
    /// The code of its 시군구 today, whatever name it was written by.
    pub sigungu_code: String,
    /// The parcels it names.
    pub place_ids: Vec<String>,
}

/// The most parcels the search gives: those of one road or lot number and its sub numbers.
const MOST_LOTS: usize = 20;

/// Whether `address` is written with the 시도 and the 시군구 that `label`, the address of a parcel found for it, is in.
///
/// The search looks at the nearest few roads and dongs only: of an address without them it may miss one elsewhere.
fn says_its_sigungu(address: &str, label: &str) -> bool {
    let said: Vec<&str> = address.split_whitespace().collect();
    let mut label = label.split_whitespace();
    let (Some((first, rest)), Some(sido)) = (said.split_first(), label.next()) else {
        return false;
    };
    let sigungu: Vec<&str> = label
        .take_while(|word| word.ends_with(['시', '군', '구']))
        .collect();
    if sigungu.is_empty() {
        // 세종 has no 시군구.
        return first.chars().take(2).eq(sido.chars().take(2));
    }
    // A 시도 stands before them, by whatever name: one that is not theirs is found nowhere.
    rest.starts_with(&sigungu)
}

impl AddressBook {
    /// The search at `base`, the data API's name inside the VPC: no access log on the way keeps what is asked.
    ///
    /// # Errors
    /// The HTTP client cannot be built.
    pub fn new(base: &str) -> anyhow::Result<Self> {
        Ok(Self {
            client: service_shell::outward(crate::SERVICE)?
                .timeout(WITHIN)
                .build()?,
            base: base.trim_end_matches('/').to_owned(),
        })
    }

    /// The parcels at `address`, none near it; an address without a number is at none.
    async fn lots(&self, address: &str) -> anyhow::Result<Vec<Lot>> {
        let building = BUILDING.as_ref().context("the pattern of a building")?;
        let Some(asked) = building.captures(address) else {
            return Ok(Vec::new());
        };
        // Never the error's own text: its URL carries the address.
        let answered = self
            .client
            .get(format!("{}/v1/search", self.base))
            .query(&[("q", &asked[1]), ("limit", MOST_LOTS.to_string().as_str())])
            .send()
            .await
            .map_err(|error| anyhow::anyhow!("no answer (timeout: {})", error.is_timeout()))?;
        let status = answered.status();
        anyhow::ensure!(status.is_success(), "it answered {status}");
        let mut found: Found = answered
            .json()
            .await
            .map_err(|_| anyhow::anyhow!("no answer in its shape"))?;
        found.lots.retain(|lot| lot.matched == "exact");
        Ok(found.lots)
    }

    /// Where `address` is; none when that is not certain: it is found nowhere, does not say its 시군구 by the name of today,
    /// or more may be there than the search gives.
    ///
    /// # Errors
    /// The data API does not answer.
    pub async fn whereabouts(&self, address: &str) -> anyhow::Result<Option<Whereabouts>> {
        let lots = self.lots(address).await?;
        let Some(sigungu_code) = lots.first().and_then(|lot| lot.pnu.get(..5)) else {
            return Ok(None);
        };
        let there =
            |lot: &Lot| lot.pnu.starts_with(sigungu_code) && says_its_sigungu(address, &lot.label);
        if lots.len() >= MOST_LOTS || !lots.iter().all(there) {
            return Ok(None);
        }
        Ok(Some(Whereabouts {
            sigungu_code: sigungu_code.to_owned(),
            place_ids: lots.iter().map(|lot| lot.place_id.clone()).collect(),
        }))
    }

    /// Marks each address of `values` that is found nowhere as one to be checked. Without an answer none is.
    pub async fn check(&self, values: &mut Values) {
        let read = values.values.iter_mut();
        for value in read.filter(|value| value.field == Field::Address && !value.doubtful) {
            match self.lots(&value.text).await {
                Ok(lots) => value.doubtful = lots.is_empty(),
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

    use super::{says_its_sigungu, AddressBook, Field, Values, Whereabouts, BUILDING, MOST_LOTS};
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

    fn lot(sigungu_code: &str, matched: &str) -> serde_json::Value {
        let pnu = format!("{sigungu_code}00000100010000");
        serde_json::json!({
            "pnu": pnu, "place_id": format!("place-{sigungu_code}"), "matched": matched,
            "label": "예시도 예시시 예시로 1",
        })
    }

    #[test]
    fn an_address_says_its_sigungu_by_the_names_of_today_after_a_sido() {
        for (address, label, says) in [
            (
                "예시도 예시시 가구 예시로 1",
                "예시도 예시시 가구 예시로 1",
                true,
            ),
            (
                "옛예시도 예시시 가구 예시로 1",
                "예시도 예시시 가구 예시로 1",
                true,
            ),
            (
                "예시도 예시시 예시로 1",
                "예시도 예시시 가구 예시로 1",
                false,
            ),
            ("예시시 가구 예시로 1", "예시도 예시시 가구 예시로 1", false),
            ("예시도 옛구 예시로 1", "예시도 새구 예시로 1", false),
            ("예시로 1", "예시도 예시시 예시로 1", false),
            ("예시도 예시로 1 (예시시)", "예시도 예시시 예시로 1", false),
            ("세종시 예시로 1", "세종특별자치시 예시로 1", true),
            ("예시로 1", "세종특별자치시 예시로 1", false),
            ("", "예시도 예시시 예시로 1", false),
        ] {
            assert_eq!(says_its_sigungu(address, label), says, "{address}");
        }
    }

    #[tokio::test]
    async fn an_address_is_somewhere_only_when_all_it_names_is_in_one_sigungu() -> anyhow::Result<()>
    {
        for (lots, sigungu_code) in [
            (
                vec![lot("99991", "exact"), lot("99992", "similar")],
                Some("99991"),
            ),
            (vec![lot("99991", "exact"), lot("99992", "exact")], None),
            (vec![lot("99991", "exact"); MOST_LOTS], None),
            (vec![lot("99991", "similar")], None),
            (vec![], None),
        ] {
            let server = MockServer::start().await;
            let answer = serde_json::json!({ "query": "", "groups": [], "lots": lots });
            Mock::given(path("/v1/search"))
                .respond_with(ResponseTemplate::new(200).set_body_json(answer))
                .mount(&server)
                .await;
            let found = AddressBook::new(&server.uri())?
                .whereabouts("예시도 예시시 예시로 1, 2층")
                .await?;
            let expected = sigungu_code.map(|code| Whereabouts {
                sigungu_code: code.to_owned(),
                place_ids: vec![format!("place-{code}")],
            });
            assert_eq!(found, expected);
        }
        Ok(())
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
        let lot = |matched: &str| serde_json::json!([lot("99999", matched)]);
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
