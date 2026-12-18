//! The 지번 evidence a run assembles from the parcel editions (`legal_dong_code_change_pairs.py`
//! `evidence_codes`, `edition_evidence` and `code_go_kr_legal_dong.land_sets`, SSOT 25).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use foundation_shared_kernel::pnu::is_pnu;
use serde_json::Value;

use super::pair_changes::is_leaf;
use super::{Evidence, JibunEvidence, Land, TableRow};
use crate::legal_dong_code_snapshot_stage::{ABOLISHED, EXISTS};
use crate::vworld_parcel_editions::{bracketing, snapshot_id};

/// One parcel as the 지번 step reads it: (PNU, 지목, area m²).
pub type Parcel = (String, String, f64);

/// The 동·리 whose 지번 the pairing can use: (the abolished ones with a 폐지일, the current ones
/// with a 생성일). Only these are read from the parcel editions.
#[must_use]
pub fn evidence_codes(rows: &[TableRow]) -> (BTreeSet<String>, BTreeSet<String>) {
    let leaves = |status: &str, day: fn(&TableRow) -> &str| {
        rows.iter()
            .filter(|row| row.status == status && !day(row).is_empty() && is_leaf(&row.region_cd))
            .map(|row| row.region_cd.clone())
            .collect()
    };
    (
        leaves(ABOLISHED, |row| &row.abolished_date),
        leaves(EXISTS, |row| &row.created_date),
    )
}

/// {법정동 code: {lot: (지목, area m²)}} of `parcels`, limited to `codes` when given; a malformed
/// PNU is not a 지번.
#[must_use]
pub fn land_sets(
    parcels: &[Parcel],
    codes: Option<&BTreeSet<String>>,
) -> BTreeMap<String, BTreeMap<String, Land>> {
    let mut out: BTreeMap<String, BTreeMap<String, Land>> = BTreeMap::new();
    for (pnu, jimok, area) in parcels {
        if !is_pnu(pnu) {
            continue;
        }
        let (code, lot) = pnu.split_at(10);
        if codes.is_none_or(|codes| codes.contains(code)) {
            out.entry(code.to_owned())
                .or_default()
                .insert(lot.to_owned(), (jimok.clone(), *area));
        }
    }
    out
}

/// Each abolished 동·리's 지번 evidence from the two editions that bracket its own abolition.
///
/// The editions are the source contract's ([`bracketing`]): the latest extracted wholly before the
/// abolition and the earliest wholly after it, so two changes months apart are each read across
/// their own change. `parcels_of(edition, codes, lots)` gives that edition's parcels under `codes`
/// (only those whose lot is in `lots`, when given), or `None` when the parcel table lacks the
/// edition. The later edition is read for the lots the abolished 동 held only: no other lot can
/// count toward an overlap, and the codes created can hold a whole province. A missing edition is
/// not "no parcels": the code waits, and its reason names the edition (ADR-0144 §4).
///
/// # Errors
/// A day or an edition is not what the contract can read, or `parcels_of` fails.
pub fn edition_evidence<F>(
    rows: &[TableRow],
    contract: &Value,
    mut parcels_of: F,
) -> anyhow::Result<Evidence>
where
    F: FnMut(
        &str,
        &BTreeSet<String>,
        Option<&BTreeSet<String>>,
    ) -> anyhow::Result<Option<Vec<Parcel>>>,
{
    let (before_codes, after_codes) = evidence_codes(rows);
    let abolished_on: BTreeMap<&str, &str> = rows
        .iter()
        .filter(|row| before_codes.contains(&row.region_cd))
        .map(|row| (row.region_cd.as_str(), row.abolished_date.as_str()))
        .collect();
    let mut by_pair: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    let mut awaiting = BTreeMap::new();
    for (code, day) in abolished_on {
        match bracketing(contract, day)? {
            (Some(before), Some(after)) => {
                by_pair
                    .entry((before, after))
                    .or_default()
                    .insert(code.to_owned());
            }
            (before, _) => {
                let side = if before.is_none() { "before" } else { "after" };
                awaiting.insert(
                    code.to_owned(),
                    format!("needs a parcel edition extracted {side} {day}; the source contract holds none"),
                );
            }
        }
    }
    let mut by_code = BTreeMap::new();
    for ((before, after), codes) in by_pair {
        let before_parcels = parcels_of(&before, &codes, None)?;
        let before_sets = land_sets(before_parcels.as_deref().unwrap_or_default(), Some(&codes));
        let lots: BTreeSet<String> = before_sets
            .values()
            .flat_map(|lands| lands.keys().cloned())
            .collect();
        let after_parcels = parcels_of(&after, &after_codes, Some(&lots))?;
        let (Some(_), Some(after_parcels)) = (&before_parcels, after_parcels.as_ref()) else {
            let named = [
                (&before, before_parcels.is_none()),
                (&after, after_parcels.is_none()),
            ]
            .into_iter()
            .filter(|(_, missing)| *missing)
            .map(|(name, _)| Ok(format!("{name} ({})", snapshot_id(contract, name)?)))
            .collect::<anyhow::Result<Vec<_>>>()?
            .join(", ");
            for code in codes {
                awaiting.insert(
                    code,
                    format!(
                        "needs parcel edition {named}, which is not loaded into the parcel table"
                    ),
                );
            }
            continue;
        };
        // One pair's land sets, shared by its codes: a copy per code held thousands of copies.
        let evidence = Arc::new(JibunEvidence {
            before: before_sets,
            after: land_sets(after_parcels, Some(&after_codes)),
            label: format!(
                "{}->{}",
                snapshot_id(contract, &before)?,
                snapshot_id(contract, &after)?
            ),
        });
        for code in codes {
            by_code.insert(code, Arc::clone(&evidence));
        }
    }
    Ok(Evidence::Editions { by_code, awaiting })
}
