//! Whose deals a request asks for: one 법정동, or the 법정동 industrial complexes stand in.

use std::collections::BTreeSet;

use anyhow::Context as _;
use arrow_array::cast::AsArray as _;
use axum::http::StatusCode;
use foundation_serving_files::{
    read::Keys,
    shape::{texts, KEY},
};
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    refusal::Refusal,
    regions::Regions,
    serving::{Reading, COMPLEX_REGION},
};

/// How many complexes one request takes: one drawn by its parts is asked for by all of theirs.
const COMPLEXES: usize = 100;

/// A 법정동 the complexes are in: a 읍 or 면 whole where the address says no 리 of it.
#[derive(Debug, Serialize, ToSchema)]
pub struct DealRegion {
    /// The 10-digit legal-dong code.
    pub legal_dong_code: String,
    /// Its name.
    pub name: Option<String>,
    /// Its name with the regions above it.
    pub full_name: Option<String>,
    /// What chose it.
    pub chosen_by: RegionChoice,
}

/// What chose a 법정동.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RegionChoice {
    /// A complex's boundary, or one of its parts', takes in its parcels.
    Boundary,
    /// The complex has no boundary: its official address, or its parts', names it.
    OfficialSource,
    /// Neither names it, and deals inside the complexes are in it: `GET /v1/deals` alone says so.
    InsideDeals,
    /// The request asked for it by its code.
    Request,
}

/// Whose deals are asked for.
pub enum Asked {
    /// The 법정동 of the complexes of these ids.
    Complexes(BTreeSet<String>),
    /// The 법정동 of this code.
    Dong(String),
}

/// The one of the two a request asks for.
///
/// # Errors
/// It asks for nothing or for two things, or says it wrongly (400).
pub fn asked_for(
    complex_ids: Option<String>,
    legal_dong_code: Option<String>,
) -> Result<Asked, Refusal> {
    let refused = |why: String| Err(Refusal(StatusCode::BAD_REQUEST, why));
    match (complex_ids, legal_dong_code) {
        (Some(ids), None) => {
            if ids.split(',').count() > COMPLEXES || ids.split(',').any(str::is_empty) {
                return refused(format!(
                    "complex_ids must be 1 to {COMPLEXES} complex ids separated by commas"
                ));
            }
            let ids = ids.split(',').map(str::to_owned);
            Ok(Asked::Complexes(ids.collect()))
        }
        (None, Some(code)) => {
            if code.len() != 10 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
                return refused("legal_dong_code must be 10 digits".to_owned());
            }
            Ok(Asked::Dong(code))
        }
        _ => refused("one of complex_ids and legal_dong_code".to_owned()),
    }
}

impl DealRegion {
    /// That of `code`, named as the one in force.
    fn of(regions: &Regions, code: &str, chosen_by: RegionChoice) -> Self {
        let region = regions.named(code);
        Self {
            legal_dong_code: code.to_owned(),
            name: region.map(|region| region.name.clone()),
            full_name: region.map(|region| region.full_name.clone()),
            chosen_by,
        }
    }
}

/// The 법정동 the complexes `ids` are in, in the order the files tell them, and whether they are in more than those: the
/// files say so of one of them, or have no 법정동 of one.
async fn regions_of(
    reading: &Reading,
    ids: &BTreeSet<String>,
) -> anyhow::Result<(Vec<DealRegion>, bool)> {
    let wanted = ids.iter().cloned().map(Keys::One).collect();
    let columns = [KEY, "code", "partial", "drawn"];
    let rows = reading.rows(COMPLEX_REGION, wanted, &columns).await?;
    let (mut found, mut partial) = (BTreeSet::new(), false);
    let mut regions: Vec<(&str, bool)> = Vec::new();
    for rows in &rows {
        let truths = |column: &str| {
            let truths = rows.column_by_name(column);
            truths
                .and_then(|column| column.as_boolean_opt())
                .with_context(|| format!("no truths {column}"))
        };
        let (keys, codes) = (texts(rows, KEY)?, texts(rows, "code")?);
        let (said, drawn) = (truths("partial")?, truths("drawn")?);
        for row in 0..rows.num_rows() {
            found.insert(keys.value(row));
            partial |= said.value(row);
            let (code, drawn) = (codes.value(row), drawn.value(row));
            match regions.iter_mut().find(|(held, _)| *held == code) {
                Some((_, held)) => *held |= drawn,
                None => regions.push((code, drawn)),
            }
        }
    }
    let partial = !regions.is_empty() && (partial || found.len() < ids.len());
    let named = regions.into_iter().map(|(code, drawn)| {
        let chosen_by = if drawn {
            RegionChoice::Boundary
        } else {
            RegionChoice::OfficialSource
        };
        DealRegion::of(&reading.open().regions, code, chosen_by)
    });
    Ok((named.collect(), partial))
}

/// Adds to `found` those of `codes` that none of them is or holds, as [`RegionChoice::InsideDeals`].
///
/// The figures of the 법정동 are then never less than those inside the complexes: a complex reaches past what its
/// official words name.
pub fn with_dongs(regions: &Regions, found: &mut Vec<DealRegion>, codes: &[String]) {
    for code in codes {
        let held = found.iter().any(|region| {
            region.legal_dong_code == *code
                || region
                    .legal_dong_code
                    .strip_suffix("00")
                    .is_some_and(|town| code.starts_with(town))
        });
        if !held {
            found.push(DealRegion::of(regions, code, RegionChoice::InsideDeals));
        }
    }
}

/// The codes the deals of the 법정동 `asked` were reported under, each once and with the code in force: theirs, and those
/// that became one of them. A code that moved away is not theirs, whoever's it was.
pub fn reported_under(regions: &Regions, asked: &[DealRegion]) -> Vec<(String, String)> {
    let codes: BTreeSet<String> = asked
        .iter()
        .flat_map(|region| codes_under(&region.legal_dong_code))
        .collect();
    let mut reported = Vec::new();
    for code in codes {
        let became = regions.became(&code);
        reported.extend(became.map(|former| (former.clone(), code.clone())));
        if !regions.moved_away(&code) {
            reported.push((code.clone(), code));
        }
    }
    reported
}

/// The codes a deal under the 법정동 `code` can have: a 읍 or 면 is all its 리.
///
/// Spelled out, so the deals are joined by their code: comparing each deal of the country with the list took a second,
/// and a few such requests at once held every other one past its limit.
fn codes_under(code: &str) -> Vec<String> {
    code.strip_suffix("00").map_or_else(
        || vec![code.to_owned()],
        |whole| (0..100).map(|ri| format!("{whole}{ri:02}")).collect(),
    )
}

impl Asked {
    /// The 법정동 asked for, and whether the complexes are in more than those. A code is the one in force, or the one that
    /// became; none when it is neither.
    ///
    /// # Errors
    /// The files cannot be read.
    pub async fn regions(&self, reading: &Reading) -> anyhow::Result<(Vec<DealRegion>, bool)> {
        match self {
            Self::Complexes(ids) => regions_of(reading, ids).await,
            Self::Dong(code) => {
                let regions = &reading.open().regions;
                let today = regions.today(code);
                let today = today.iter().map(|region| {
                    DealRegion::of(regions, &region.legal_dong_code, RegionChoice::Request)
                });
                Ok((today.collect(), false))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::serving::{
        shelf::{dataset, reading},
        REGION_MOVE,
    };

    fn of(code: &str) -> DealRegion {
        DealRegion::of(&Regions::default(), code, RegionChoice::Request)
    }

    #[test]
    fn a_town_is_all_its_ri_and_a_ri_itself() {
        let codes = codes_under("9999925300");
        assert_eq!(codes.len(), 100);
        assert_eq!([&codes[0], &codes[99]], ["9999925300", "9999925399"]);
        assert_eq!(codes_under("9999925021"), ["9999925021"]);
    }

    /// A deal is once in its 법정동, under whichever code it was reported, however the 법정동 is asked for.
    #[tokio::test]
    async fn a_deal_is_of_the_code_in_force_alone() -> anyhow::Result<()> {
        let became = |code: &str, now: &str| -> Value {
            json!({ "key": code, "now": now, "full_name": "" })
        };
        let reading = reading(vec![dataset(
            REGION_MOVE,
            &[
                became("9999920102", "9999910102"),
                became("9999910103", "9999940100"),
                became("9999930100", ""),
            ],
        )?])
        .await?;
        let regions = &reading.open().regions;
        // The 면 whole and one of its 리: asked for twice.
        let reported = reported_under(regions, &[of("9999910100"), of("9999910102")]);
        assert_eq!(reported.len(), 100);
        let held = |former: &str, now: &str| {
            let pair = (former.to_owned(), now.to_owned());
            reported.iter().filter(|held| **held == pair).count()
        };
        assert_eq!(held("9999910102", "9999910102"), 1);
        assert_eq!(held("9999920102", "9999910102"), 1);
        assert!(!reported.iter().any(|(code, _)| code == "9999910103"));
        // One that split is still whose deals were reported under it.
        let split = reported_under(regions, &[of("9999930101"), of("9999930100")]);
        assert_eq!(split.len(), 100);
        Ok(())
    }
}
