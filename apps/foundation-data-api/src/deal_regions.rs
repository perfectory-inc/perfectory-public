//! Whose deals a request asks for: one 법정동, or the 법정동 industrial complexes stand in.

use axum::http::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    places::{holds, holds_column, with_copy},
    refusal::Refusal,
    AppState, RegionCopy,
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
    /// The complex has no boundary: its official address, or the registered factories, name it.
    OfficialSource,
    /// Neither names it, and deals inside the complexes are in it: `GET /v1/deals` alone says so.
    InsideDeals,
    /// The request asked for it by its code.
    Request,
}

/// Whose deals are asked for.
pub enum Asked {
    /// The 법정동 of the complexes of these ids, which came separated by commas.
    Complexes(String),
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
            Ok(Asked::Complexes(ids))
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

/// The 법정동 of `code`: the one in force, or the one a code that moved became. None when it is neither.
///
/// # Errors
/// The registry copy cannot be read.
fn region_of(
    connection: &duckdb::Connection,
    regions: &RegionCopy,
    code: &str,
) -> anyhow::Result<Vec<DealRegion>> {
    let region = connection
        .prepare(&format!(
            "SELECT code, name, full_name FROM {} WHERE code = coalesce( \
               (SELECT current_code FROM {} WHERE code = $1 AND status = '{}'), $1)",
            regions.table, regions.moves_table, regions.current_status
        ))?
        .query_map([code], |row| region(row, RegionChoice::Request))?
        .collect::<Result<_, _>>()?;
    Ok(region)
}

/// A row of a code, a name and a full name, chosen by `chosen_by`.
fn region(row: &duckdb::Row<'_>, chosen_by: RegionChoice) -> duckdb::Result<DealRegion> {
    Ok(DealRegion {
        legal_dong_code: row.get(0)?,
        name: row.get(1)?,
        full_name: row.get(2)?,
        chosen_by,
    })
}

/// The 법정동 the complexes `ids` (separated by commas) are in, in the copy's order, and whether they are in more than
/// those: the copy says so of one of them, or has no 법정동 of one.
///
/// # Errors
/// The registry copy cannot be read.
fn regions_of(
    connection: &duckdb::Connection,
    state: &AppState,
    ids: &str,
) -> anyhow::Result<(Vec<DealRegion>, bool)> {
    let table = state.complex_region_table.as_ref();
    if !holds(connection, table)? {
        return Ok((Vec::new(), false));
    }
    // The service is deployed before the lane writes a copy that says it.
    let said_by = |column: &'static str| -> anyhow::Result<&str> {
        Ok(if holds_column(connection, table, column)? {
            column
        } else {
            "false"
        })
    };
    let (said, drawn) = (said_by("partial")?, said_by("drawn")?);
    let partial = connection.query_row(
        &format!(
            "SELECT bool_or({said}) OR count(DISTINCT complex_id) < len(list_distinct(string_split($1, ','))) \
             FROM {table} WHERE list_contains(string_split($1, ','), complex_id)"
        ),
        [ids],
        |row| row.get::<_, Option<bool>>(0),
    )?;
    let regions = connection
        .prepare(&format!(
            "SELECT c.code, any_value(r.name), any_value(r.full_name), bool_or({drawn}) \
             FROM {table} c LEFT JOIN {} r ON r.code = c.code \
             WHERE list_contains(string_split(?, ','), c.complex_id) \
             GROUP BY c.code ORDER BY min(c.rowid)",
            state.regions.table
        ))?
        .query_map([ids], |row| {
            let chosen_by = if row.get(3)? {
                RegionChoice::Boundary
            } else {
                RegionChoice::OfficialSource
            };
            region(row, chosen_by)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let partial = !regions.is_empty() && partial.unwrap_or_default();
    Ok((regions, partial))
}

/// `regions` with those of `codes` that none of them is or holds, as [`RegionChoice::InsideDeals`].
///
/// The figures of the 법정동 are then never less than those inside the complexes: a complex reaches past what its
/// official words name.
///
/// # Errors
/// The registry copy cannot be read.
pub fn with_dongs(
    connection: &duckdb::Connection,
    table: &str,
    mut regions: Vec<DealRegion>,
    codes: &[String],
) -> anyhow::Result<Vec<DealRegion>> {
    let mut named = connection.prepare(&format!(
        "SELECT CAST($1 AS VARCHAR), any_value(name), any_value(full_name) FROM {table} WHERE code = $1"
    ))?;
    for code in codes {
        let held = regions.iter().any(|region| {
            region.legal_dong_code == *code
                || region
                    .legal_dong_code
                    .strip_suffix("00")
                    .is_some_and(|town| code.starts_with(town))
        });
        if !held {
            regions.push(named.query_row([code], |row| region(row, RegionChoice::InsideDeals))?);
        }
    }
    Ok(regions)
}

/// The codes a deal under the 법정동 `codes` (separated by commas) can have: a 읍 or 면 is all its 리.
///
/// Spelled out, so the deals are joined by their code: comparing each deal of the country with the list took a second,
/// and a few such requests at once held every other one past its limit.
pub fn codes_under(codes: &str) -> String {
    codes
        .split(',')
        .flat_map(|code| {
            code.strip_suffix("00").map_or_else(
                || vec![code.to_owned()],
                |whole| (0..100).map(|ri| format!("{whole}{ri:02}")).collect(),
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

impl Asked {
    /// The 법정동 asked for, and whether the complexes are in more than those.
    ///
    /// # Errors
    /// The registry copy is missing or did not answer (503).
    pub async fn regions(self, state: &AppState) -> Result<(Vec<DealRegion>, bool), Refusal> {
        with_copy(state, move |state, connection| match &self {
            Self::Complexes(ids) => regions_of(connection, state, ids),
            Self::Dong(code) => Ok((region_of(connection, &state.regions, code)?, false)),
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::codes_under;

    #[test]
    fn a_town_is_all_its_ri_and_a_ri_itself() {
        let codes = codes_under("9999925300,9999925021");
        let codes: Vec<&str> = codes.split(',').collect();
        assert_eq!(codes.len(), 101);
        assert_eq!(
            [codes[0], codes[99], codes[100]],
            ["9999925300", "9999925399", "9999925021"]
        );
    }
}
