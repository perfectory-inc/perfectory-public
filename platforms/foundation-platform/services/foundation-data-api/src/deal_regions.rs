//! Whose deals a request asks for: one 법정동, or the 법정동 industrial complexes stand in.

use std::collections::BTreeSet;

use foundation_contracts::deals::DealKind;
use foundation_serving_files::{
    read::Keys,
    shape::{texts, KEY},
};
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    refusal::Reason,
    regions::Regions,
    serving::{truths, Reading, COMPLEX_REGION},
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
) -> Result<Asked, Reason> {
    match (complex_ids, legal_dong_code) {
        (Some(ids), None) => {
            if ids.split(',').count() > COMPLEXES || ids.split(',').any(str::is_empty) {
                let says = format!("쉼표로 가른 단지 번호 1개부터 {COMPLEXES}개까지여야 합니다.");
                return Err(Reason::Unfit("complex_ids", says.into()));
            }
            let ids = ids.split(',').map(str::to_owned);
            Ok(Asked::Complexes(ids.collect()))
        }
        (None, Some(code)) => {
            if code.len() != 10 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
                let says = "10자리 숫자여야 합니다.";
                return Err(Reason::Unfit("legal_dong_code", says.into()));
            }
            Ok(Asked::Dong(code))
        }
        _ => {
            let says = "`complex_ids` 와 `legal_dong_code` 가운데 하나를 적습니다.";
            Err(Reason::Unfit("complex_ids", says.into()))
        }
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

    /// Where its deals of `kind` lie (`deal`): a 읍 or 면 is all its 리.
    #[must_use]
    pub fn deals_of(&self, kind: DealKind) -> Keys {
        let (town, ri) = self.legal_dong_code.split_at(8);
        let ri = if ri == "00" { "" } else { ri };
        Keys::Under(format!("{town}{}{ri}", kind.letter()))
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
        let (keys, codes) = (texts(rows, KEY)?, texts(rows, "code")?);
        let (said, drawn) = (truths(rows, "partial")?, truths(rows, "drawn")?);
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
    use super::*;

    #[test]
    fn a_town_is_all_its_ri_and_a_ri_itself() {
        let of = |code: &str| {
            let region = DealRegion::of(&Regions::default(), code, RegionChoice::Request);
            region.deals_of(DealKind::Factory)
        };
        assert_eq!(of("9999925300"), Keys::Under("99999253f".to_owned()));
        assert_eq!(of("9999925021"), Keys::Under("99999250f21".to_owned()));
    }
}
