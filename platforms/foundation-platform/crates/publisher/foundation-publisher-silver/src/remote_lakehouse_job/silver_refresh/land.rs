//! The VWorld land lanes (root ADR-0169 step 3): a release is a vintage whose objects cover every
//! region the lane's contract requires, read from the ZIP member names measured beside the ledger
//! (`catalog.bronze_object_member`, step 1); a lane loads every one, oldest first ([`select_all`]).
//!
//! The ledger's own fields cannot say this: a VWorld object's `provider_file_name` is the dataset
//! title, and which 시도 and which harvest it holds is written only in the CSV inside
//! (`AL_D151_<시도>_<YYYYMMDD>.csv`). The contract states the rule that reads them
//! (`silver_refresh.member_name`) and what makes a release (`completeness`); the objects are the
//! ledger's. An object nobody has measured yet is refused, never guessed.
//!
//! Which 시도 a 시도 lane's release must cover is not written anywhere in this repository: it is
//! the 시도 the official 법정동 code list (`silver.legal_dong_code`, root ADR-0143)
//! lists on the vintage's day ([`SidoCalendar`]). A count written in the contract stopped being
//! true on 2026-07-01, when two 시도 merged into one.
//!
//! A release replaces the table (gold.parcel_panel reads one `source_snapshot_id` per land table):
//! each object is exported to its own handoff by the lane's existing export, then the handoffs are
//! loaded in batches, the first overwriting and the rest appending. The table's ingest record
//! names each Bronze object (`source_record_id`), so a run that stopped part way resumes at the
//! first batch it does not hold, and a run of a loaded release writes nothing.
use foundation_shared_kernel::settings;
use std::{
    collections::{btree_map::Entry, BTreeMap, BTreeSet},
    path::Path,
};

use anyhow::{bail, ensure, Context};
use chrono::NaiveDate;
use lakehouse_domain::{
    LakehouseTableContract, REFERENCE_LEGAL_DONG_CODE_CHANGE, REFERENCE_LEGAL_DONG_CODE_SNAPSHOT,
};
use lakehouse_infrastructure::IcebergRestCatalog;
use regex::Regex;
use serde_json::{Map as JsonMap, Value as JsonValue};
use sqlx::{PgPool, Row};

use super::{
    duckdb_release,
    execute::{self, Runtime},
    lane::{ExportKind, LaneContract},
    release::{self, LedgerObject},
    Decision,
};

/// A read bound: the largest land source holds about a thousand objects of a few members each.
const MAX_MEMBER_ROWS: i64 = 200_000;
/// The command that measures what the ledger holds and nobody has read yet (root ADR-0169 §1).
pub(in crate::remote_lakehouse_job) const MEASURE_COMMAND: &str =
    "scripts/ops/bronze-object-members.sh";
/// The region of a national lane's one object.
const NATIONAL: &str = "national";

/// What makes a release.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) enum Completeness {
    /// One object for each 시도 the code list lists on the vintage's day ([`SidoCalendar`]), all
    /// of one vintage.
    Sido,
    /// One national object; its vintage is its ledger snapshot date.
    National,
    /// One object for each region the contract lists (`LandRule::listed_regions`), all of one
    /// vintage: the 용도지역지구 layers a release serves, one national shapefile each (root
    /// ADR-0362). Objects of regions the contract does not list are not this lane's.
    Listed,
}

/// A land lane's rule, from its contract (`lane.rs` checks it).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct LandRule {
    /// The one Bronze source slug the lane reads.
    pub source: String,
    /// The member the export reads; for 시도 lanes, with the named groups `region` and `vintage`.
    pub member_name: String,
    pub completeness: Completeness,
    /// The regions a `Listed` release is; empty for the other completenesses.
    pub listed_regions: Vec<String>,
    /// `source_snapshot_id` is this label, `:` and the release: the source slug in hyphens, the
    /// label the hand loads wrote (`lane.rs` derives it).
    pub snapshot_label: String,
    pub handoff_prefix: String,
    pub handoff_suffix: String,
}

impl LandRule {
    /// The member rule, refused unless it is anchored and names exactly the groups its
    /// completeness reads.
    pub(in crate::remote_lakehouse_job) fn member_regex(&self) -> anyhow::Result<Regex> {
        ensure!(
            self.member_name.starts_with('^') && self.member_name.ends_with('$'),
            "member_name must match a whole member name (^…$)"
        );
        let regex = Regex::new(&self.member_name)
            .with_context(|| format!("member_name {:?} is not a regex", self.member_name))?;
        let names: BTreeSet<&str> = regex.capture_names().flatten().collect();
        let wanted: BTreeSet<&str> = match self.completeness {
            Completeness::Sido | Completeness::Listed => ["region", "vintage"].into(),
            Completeness::National => BTreeSet::new(),
        };
        ensure!(
            names == wanted,
            "member_name names the groups {names:?}; a {:?} lane reads {wanted:?}",
            self.completeness
        );
        Ok(regex)
    }

    /// Where the export puts one object's handoff: the prefix, the object's file stem and the
    /// suffix (the names the hand loads used, so a handoff already there is found).
    pub(in crate::remote_lakehouse_job) fn handoff_key(
        &self,
        object: &LedgerObject,
    ) -> anyhow::Result<String> {
        let stem = object
            .file_name()
            .strip_suffix(".zip")
            .with_context(|| format!("{} is not a ZIP", object.object_key))?;
        Ok(format!(
            "{}/{stem}{}",
            self.handoff_prefix, self.handoff_suffix
        ))
    }
}

/// What the settled reading of one ledger object found (`catalog.bronze_object_measurement`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) enum Reading {
    /// No settled reading yet (none, or only `failed` ones).
    Unmeasured,
    /// A ZIP, with its member names in directory order.
    Zip(Vec<String>),
    /// Read and settled as not a ZIP or not readable: no member to load.
    NotLoadable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct MeasuredObject {
    pub object: LedgerObject,
    pub reading: Reading,
}

/// One object the lane could load: the region and vintage its member names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct Candidate {
    pub region: String,
    pub vintage: String,
    pub member: String,
    pub object: LedgerObject,
}

/// The objects of the source the lane could load, and why any were left out.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct Candidates {
    pub found: Vec<Candidate>,
    /// Objects whose members the export would refuse (two members it reads, a vintage that is
    /// no date), for the log; they are never loaded.
    pub refused: Vec<String>,
}

/// Reads the members of every object of the source. An object without a settled reading refuses
/// the run: it may hold the newest vintage, and the release cannot be told without it.
/// `converts` is the export's own member test: an object the export would refuse (more than one
/// member it converts) is left out here rather than failing the run part way.
pub(in crate::remote_lakehouse_job) fn candidates(
    rule: &LandRule,
    measured: &[MeasuredObject],
    converts: impl Fn(&str) -> bool,
) -> anyhow::Result<Candidates> {
    let regex = rule.member_regex()?;
    let unmeasured: Vec<&str> = measured
        .iter()
        .filter(|object| object.reading == Reading::Unmeasured)
        .map(|object| object.object.object_key.as_str())
        .collect();
    ensure!(
        unmeasured.is_empty(),
        "{} Bronze objects of {} have no ZIP member reading yet, so the release cannot be told \
         (first: {}). Measure them, then run again: {MEASURE_COMMAND} {} (root ADR-0169 §1)",
        unmeasured.len(),
        rule.source,
        unmeasured
            .iter()
            .take(3)
            .copied()
            .collect::<Vec<_>>()
            .join(", "),
        rule.source
    );
    let mut result = Candidates::default();
    for measured in measured {
        let Reading::Zip(members) = &measured.reading else {
            continue;
        };
        let object = &measured.object;
        let matching: Vec<&String> = members
            .iter()
            .filter(|name| regex.is_match(name.as_str()))
            .collect();
        let converted = members
            .iter()
            .filter(|name| converts(name.as_str()))
            .count();
        let name = match matching.as_slice() {
            [] => continue,
            [name] if converted == 1 && converts(name.as_str()) => *name,
            many => {
                result.refused.push(format!(
                    "{} holds {} members the lane's rule reads and {converted} its export converts",
                    object.object_key,
                    many.len()
                ));
                continue;
            }
        };
        ensure!(
            object
                .object_key
                .strip_prefix(&format!("bronze/source={}/", rule.source))
                .is_some_and(|file| !file.contains('/') && file.ends_with(".zip")),
            "{} is not a ZIP of {}",
            object.object_key,
            rule.source
        );
        let (region, vintage) = match rule.completeness {
            Completeness::Sido | Completeness::Listed => {
                let captures = regex
                    .captures(name)
                    .context("a matched name has captures")?;
                (
                    captures
                        .name("region")
                        .context("the rule names a region")?
                        .as_str()
                        .to_owned(),
                    captures
                        .name("vintage")
                        .context("the rule names a vintage")?
                        .as_str()
                        .to_owned(),
                )
            }
            Completeness::National => (
                NATIONAL.to_owned(),
                object.snapshot_date.format("%Y%m%d").to_string(),
            ),
        };
        if rule.completeness == Completeness::Listed && !rule.listed_regions.contains(&region) {
            continue;
        }
        if vintage.len() != 8 || NaiveDate::parse_from_str(&vintage, "%Y%m%d").is_err() {
            result.refused.push(format!(
                "{} names the vintage {vintage:?}, which is no date",
                object.object_key
            ));
            continue;
        }
        result.found.push(Candidate {
            region,
            vintage,
            member: name.clone(),
            object: object.clone(),
        });
    }
    Ok(result)
}

/// The release a land run loads: one object per region, all of one vintage.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct LandRelease {
    /// `YYYYMMDD`: the vintage in the member names, or a national object's ledger date.
    pub vintage: String,
    /// Region to the object loaded for it, in region order (the load batches follow it).
    pub objects: Vec<(String, LedgerObject)>,
    /// Newer vintages that did not cover the regions, for the log; they are not loaded.
    pub skipped_incomplete: Vec<String>,
    /// Regions of the release left out because the provider filed their 시도 again under another
    /// code and updated that later ([`SidoCalendar::restated`]), for the log.
    pub superseded: Vec<String>,
}

impl LandRelease {
    /// The rows' `source_snapshot_id`: the label and the vintage, or for a national lane the
    /// object's file stem (the identities the hand loads wrote, so a loaded release reads as one).
    pub(in crate::remote_lakehouse_job) fn source_snapshot_id(
        &self,
        rule: &LandRule,
    ) -> anyhow::Result<String> {
        Ok(match rule.completeness {
            Completeness::Sido | Completeness::Listed => {
                format!("{}:{}", rule.snapshot_label, self.vintage)
            }
            Completeness::National => {
                let [(_, object)] = self.objects.as_slice() else {
                    bail!("a national release is one object");
                };
                let stem = object
                    .file_name()
                    .strip_suffix(".zip")
                    .context("a land object is a ZIP")?;
                format!("{}:{stem}", rule.snapshot_label)
            }
        })
    }

    /// The Bronze keys the release loads, which the table's ingest record names once loaded.
    pub(in crate::remote_lakehouse_job) fn object_keys(&self) -> Vec<String> {
        self.objects
            .iter()
            .map(|(_, object)| object.object_key.clone())
            .collect()
    }
}

/// Every complete release, oldest first: what a land lane loads, each newer than the newest its table holds, one
/// commit each, so a rebuilt table replays the history the ledger holds and a held one takes the vintages after (root
/// ADR-0169 §2–3, the hub lanes' `release::select_all`; coordinator 2026-12-10: Lakekeeper lacked the older releases
/// Basin held, because a land lane loaded only the newest).
///
/// A vintage whose objects do not name exactly its regions (for a 시도 lane the 시도 `sido` lists on the vintage's
/// day, for a national lane one) is incomplete; the incomplete vintages newer than the last complete one are named in
/// its `skipped_incomplete`. In a complete vintage, a region with two objects keeps the one the provider updated
/// later; two with the same or no update date are refused unless they hold the same bytes (`release::newest`, the hub
/// lanes' rule), never decided by key order.
///
/// # Errors
/// No vintage is complete, or a complete vintage's objects are ambiguous.
pub(in crate::remote_lakehouse_job) fn select_all(
    rule: &LandRule,
    candidates: &[Candidate],
    sido: Option<&SidoCalendar>,
) -> anyhow::Result<Vec<LandRelease>> {
    let sido = match rule.completeness {
        Completeness::Sido => Some(sido.context("a 시도 lane needs the code list's 시도")?),
        Completeness::National | Completeness::Listed => None,
    };
    let vintages: BTreeSet<&str> = candidates
        .iter()
        .map(|candidate| candidate.vintage.as_str())
        .collect();
    let mut releases = Vec::new();
    let mut incomplete = Vec::new();
    for vintage in vintages {
        match vintage_release(rule, candidates, sido, vintage)? {
            Ok(release) => {
                releases.push(release);
                incomplete.clear();
            }
            Err(why) => incomplete.push(format!("{vintage} {why}")),
        }
    }
    // Newest first, as the run names them.
    incomplete.reverse();
    let Some(last) = releases.last_mut() else {
        bail!(
            "the ledger holds no vintage of {} covering {} (incomplete: {})",
            rule.source,
            match rule.completeness {
                Completeness::Sido => "the 시도 the code list lists on its day",
                Completeness::National => "one national object",
                Completeness::Listed => "every region the contract lists",
            },
            if incomplete.is_empty() {
                "none; no object matched the member rule".to_owned()
            } else {
                incomplete.join(", ")
            }
        );
    };
    last.skipped_incomplete = incomplete;
    Ok(releases)
}

/// The release of `vintage`, or why it is incomplete (its regions, or why its restated 시도 cannot be read).
fn vintage_release(
    rule: &LandRule,
    candidates: &[Candidate],
    sido: Option<&SidoCalendar>,
    vintage: &str,
) -> anyhow::Result<Result<LandRelease, String>> {
    let mut by_region: BTreeMap<&str, Vec<&LedgerObject>> = BTreeMap::new();
    for candidate in candidates.iter().filter(|c| c.vintage == vintage) {
        by_region
            .entry(candidate.region.as_str())
            .or_default()
            .push(&candidate.object);
    }
    // Root ADR-0372, 2026-12-10 addendum: a 시도 the provider filed again under another code is
    // read from the side it updated later.
    let mut superseded = Vec::new();
    if let Some(sido) = sido {
        match sido.restated(&by_region, vintage) {
            Ok(dropped) => {
                for region in dropped {
                    by_region.remove(region);
                    superseded.push(format!("{vintage} region={region}"));
                }
            }
            Err(why) => return Ok(Err(why)),
        }
    }
    let held: BTreeSet<&str> = by_region.keys().copied().collect();
    let complete = match (rule.completeness, sido) {
        (Completeness::Listed, _) => held.iter().copied().eq(rule
            .listed_regions
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()),
        // Root ADR-0372: a harvest still under a 시도 code the list ended is complete when the
        // recorded 시도 pairs carry its codes onto exactly the day's 시도.
        (_, Some(sido)) => sido
            .carried(&held, vintage)
            .is_some_and(|carried| carried == sido.on(vintage)),
        (_, None) => held.len() == 1,
    };
    if !complete {
        let held: Vec<&str> = held.into_iter().collect();
        return Ok(Err(format!("regions={}", held.join(","))));
    }
    let mut objects = Vec::new();
    for (region, held) in by_region {
        let chosen = release::newest(&held)
            .with_context(|| format!("region {region} of vintage {vintage}"))?
            .context("a region with objects has a newest one")?;
        objects.push((region.to_owned(), chosen.clone()));
    }
    Ok(Ok(LandRelease {
        vintage: vintage.to_owned(),
        objects,
        skipped_incomplete: Vec::new(),
        superseded,
    }))
}

/// The 시도 of the official 법정동 code list, each with the days it began and ended, from the
/// list's newest snapshot (`silver.legal_dong_code`; code.go.kr gives every code its
/// 생성일 and 폐지일, root ADR-0143 §2). It is the one place a 시도 lane learns its regions.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct SidoCalendar {
    /// Two-digit code, first day (`YYYYMMDD`, `None`: always), day it ended (`None`: still).
    codes: Vec<(String, Option<String>, Option<String>)>,
    /// The 시도-level pairs of `silver.legal_dong_code_change` in force (root ADR-0329: a pair a
    /// `supersession` withdrew is not one): old two-digit code -> (new code, effective `YYYYMMDD`).
    pairs: BTreeMap<String, Vec<(String, String)>>,
}

fn text(row: &JsonMap<String, JsonValue>, column: &str) -> String {
    row.get(column)
        .and_then(JsonValue::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// A `YYYYMMDD` column, `None` when blank.
fn day(row: &JsonMap<String, JsonValue>, column: &str) -> anyhow::Result<Option<String>> {
    let value = text(row, column);
    if value.is_empty() {
        return Ok(None);
    }
    ensure!(
        value.len() == 8 && NaiveDate::parse_from_str(&value, "%Y%m%d").is_ok(),
        "{} {column} {value:?} is not YYYYMMDD",
        text(row, "region_cd")
    );
    Ok(Some(value))
}

impl SidoCalendar {
    /// Reads the 시도 rows (`region_cd` `NN00000000`) of the newest snapshot among `rows`. A
    /// 폐지 row without its 폐지일 cannot be placed in time and is left out, so a vintage holding
    /// that code is skipped rather than loaded. Refuses a snapshot that lists no current 시도.
    ///
    /// A single-tier city has no `NN00000000` row: 세종특별자치시 is `3611000000`, its one
    /// 시군구-level row. A prefix with no 시도 row and exactly one 시군구-level row (`NNxxx00000`)
    /// is that 시도, with that row's days; more than one is refused, because which of them speaks
    /// for the 시도 is not in the list. Leaving 세종 out made every vintage look incomplete and
    /// stopped all six land lanes (2026-10-15).
    pub(in crate::remote_lakehouse_job) fn from_snapshot_rows(
        rows: &[JsonMap<String, JsonValue>],
    ) -> anyhow::Result<Self> {
        // The newest snapshot by the table's contract, as every Spark reader takes it (root
        // ADR-0286 §3), not by an order of its own.
        let newest_rows = REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.newest_edition_rows(rows)?;
        let newest = newest_rows
            .first()
            .map(|row| text(row, "snapshot_date"))
            .context("silver.legal_dong_code holds no 시도 row")?;
        let with_sido_row: BTreeSet<String> = newest_rows
            .iter()
            .filter_map(|row| {
                text(row, "region_cd")
                    .strip_suffix("00000000")
                    .map(str::to_owned)
            })
            .collect();
        let mut single_tier: BTreeMap<String, Vec<&JsonMap<String, JsonValue>>> = BTreeMap::new();
        let mut sido_rows = Vec::new();
        for row in newest_rows {
            let region = text(row, "region_cd");
            if let Some(code) = region.strip_suffix("00000000") {
                sido_rows.push((code.to_owned(), row));
            } else if region.len() == 10
                && region.ends_with("00000")
                && !with_sido_row.contains(&region[..2])
            {
                single_tier
                    .entry(region[..2].to_owned())
                    .or_default()
                    .push(row);
            }
        }
        for (prefix, held) in single_tier {
            let [row] = held.as_slice() else {
                bail!(
                    "시도 {prefix} has no {prefix}00000000 row and {} 시군구-level rows; which one is the 시도 is not in the code list",
                    held.len()
                );
            };
            sido_rows.push((prefix, row));
        }
        let mut codes = Vec::new();
        for (code, row) in sido_rows {
            let region = text(row, "region_cd");
            ensure!(
                code.len() == 2 && code.bytes().all(|b| b.is_ascii_digit()),
                "{region} is not a 10-digit 법정동 code"
            );
            let (from, until) = (day(row, "created_date")?, day(row, "abolished_date")?);
            match (text(row, "status").as_str(), &until) {
                ("폐지", None) => {}
                ("존재" | "폐지", _) => codes.push((code, from, until)),
                (other, _) => bail!("{region} has the status {other:?}, not 존재 or 폐지"),
            }
        }
        let calendar = Self {
            codes,
            pairs: BTreeMap::new(),
        };
        ensure!(
            !calendar.on(&newest.replace('-', "")).is_empty(),
            "the {newest} snapshot of silver.legal_dong_code lists no current 시도"
        );
        Ok(calendar)
    }

    /// The calendar with the 시도-level pairs of the code change table's rows (`kind`, `old_code`,
    /// `new_code`, `level`, `effective_date`, `source`). A pair a `supersession` row withdraws is
    /// left out unless a steward recorded it, as `legal_dong_code_change_views.pair_rows` reads it.
    pub(in crate::remote_lakehouse_job) fn with_pairs(
        mut self,
        rows: &[JsonMap<String, JsonValue>],
    ) -> Self {
        let sido = |code: &str| code.len() == 10 && code.ends_with("00000000");
        let withdrawn: BTreeSet<(String, String)> = rows
            .iter()
            .filter(|row| text(row, "kind") == "supersession")
            .map(|row| (text(row, "old_code"), text(row, "new_code")))
            .collect();
        for row in rows {
            let (old, new) = (text(row, "old_code"), text(row, "new_code"));
            let steward = text(row, "source").starts_with("steward:");
            if text(row, "kind") != "pair"
                || !sido(&old)
                || !sido(&new)
                || old == new
                || (withdrawn.contains(&(old.clone(), new.clone())) && !steward)
            {
                continue;
            }
            let effective = text(row, "effective_date").replace('-', "");
            let entry = self.pairs.entry(old[..2].to_owned()).or_default();
            if !entry.iter().any(|(code, _)| *code == new[..2]) {
                entry.push((new[..2].to_owned(), effective));
            }
        }
        self
    }

    /// The day's 시도 that the regions `held` stand for, or `None` when one of them stands for
    /// none: a code in force on `day` stands for itself, and a code the list ended stands for the
    /// one code a recorded pair in effect by `day` carries it to, when that code is in force.
    /// Also `None` when a 시도 is held under its own code and carried onto too: that release would
    /// load its parcels twice.
    pub(in crate::remote_lakehouse_job) fn carried(
        &self,
        held: &BTreeSet<&str>,
        day: &str,
    ) -> Option<BTreeSet<String>> {
        let current = self.on(day);
        let mut direct = BTreeSet::new();
        let mut via_pair = BTreeSet::new();
        for region in held {
            if current.contains(*region) {
                direct.insert((*region).to_owned());
                continue;
            }
            via_pair.insert(self.successor(region, day, &current)?);
        }
        if !direct.is_disjoint(&via_pair) {
            return None;
        }
        Some(direct.union(&via_pair).cloned().collect())
    }

    /// The one code in force on `day` that a recorded pair in effect by `day` carries the ended
    /// code `region` to; `None` when no pair does, or more than one code is reached.
    fn successor(&self, region: &str, day: &str, current: &BTreeSet<String>) -> Option<String> {
        let successors: Vec<&String> = self
            .pairs
            .get(region)?
            .iter()
            .filter(|(code, effective)| {
                !effective.is_empty() && effective.as_str() <= day && current.contains(code)
            })
            .map(|(code, _)| code)
            .collect();
        let [successor] = successors.as_slice() else {
            return None;
        };
        Some((*successor).clone())
    }

    /// The regions of a vintage `by_region` that a re-issue supersedes (root ADR-0372, 2026-12-10
    /// addendum).
    ///
    /// A 시도 held under its code on `day` and carried onto from ended codes too is one 시도 filed
    /// twice: the provider filed it under the old codes and later again under the new one (VWorld's
    /// 토지소유정보 of 2026-10-25: 29 and 46 updated on 10-27, 12 on 11-18). Loading both would load
    /// its parcels twice. The side whose every object the provider updated after every object of the
    /// other stays, as for two objects of one region (`release::newest`); the other side is left
    /// out. `Err` names a 시도 whose two sides the update days do not order (the same day, days
    /// that overlap, or a side without one): the vintage is not a release then.
    pub(in crate::remote_lakehouse_job) fn restated<'a>(
        &self,
        by_region: &BTreeMap<&'a str, Vec<&LedgerObject>>,
        day: &str,
    ) -> Result<BTreeSet<&'a str>, String> {
        let current = self.on(day);
        let mut filed_again: BTreeMap<&'a str, Vec<&'a str>> = BTreeMap::new();
        for region in by_region
            .keys()
            .filter(|region| !current.contains(**region))
        {
            let Some(successor) = self.successor(region, day, &current) else {
                continue;
            };
            if let Some((own, _)) = by_region.get_key_value(successor.as_str()) {
                filed_again.entry(*own).or_default().push(*region);
            }
        }
        let updated = |regions: &[&str]| -> Option<(NaiveDate, NaiveDate)> {
            let days: Option<Vec<NaiveDate>> = regions
                .iter()
                .flat_map(|region| by_region.get(region).into_iter().flatten())
                .map(|object| object.provider_updated_at)
                .collect();
            let days = days?;
            Some((*days.iter().min()?, *days.iter().max()?))
        };
        let mut dropped = BTreeSet::new();
        for (own, old) in filed_again {
            match (updated(&[own]), updated(&old)) {
                (Some((own_first, _)), Some((_, old_last))) if old_last < own_first => {
                    dropped.extend(old);
                }
                (Some((_, own_last)), Some((old_first, _))) if own_last < old_first => {
                    dropped.insert(own);
                }
                _ => {
                    return Err(format!(
                        "시도 {own} is filed under {own} and again under {}, and the provider's update days do not say which is later",
                        old.join(",")
                    ))
                }
            }
        }
        Ok(dropped)
    }

    /// The 시도 codes in force on `day` (`YYYYMMDD`), in code order.
    pub(in crate::remote_lakehouse_job) fn on(&self, day: &str) -> BTreeSet<String> {
        self.codes
            .iter()
            .filter(|(_, from, until)| {
                from.as_deref().is_none_or(|from| from <= day)
                    && until.as_deref().is_none_or(|until| day < until)
            })
            .map(|(code, _, _)| code.clone())
            .collect()
    }
}

/// The heads the 시도 list is read at, both pinned before either is read: the code list's current
/// snapshot (required) and the code change table's (its 시도 pairs, when it has one). Both tables are
/// edges of every land lane (root ADR-0624 A1: the run's list refuses any other table).
///
/// # Errors
/// A catalog that cannot be asked, a code list with no snapshot, or a table outside the run's list.
pub(in crate::remote_lakehouse_job) async fn sido_heads(
    catalog: &IcebergRestCatalog,
) -> anyhow::Result<(
    lakehouse_infrastructure::IcebergSnapshotManifestList,
    Option<lakehouse_infrastructure::IcebergSnapshotManifestList>,
)> {
    let table = REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.table_name;
    let codes = catalog
        .load_current_snapshot_manifest_list(table)
        .await
        .with_context(|| format!("cannot resolve the {table} snapshot"))?
        .with_context(|| format!("{table} has no snapshot, so no 시도 lane knows its regions"))?;
    let table = REFERENCE_LEGAL_DONG_CODE_CHANGE.table_name;
    let pairs = catalog
        .load_current_snapshot_manifest_list(table)
        .await
        .with_context(|| format!("cannot resolve the {table} snapshot"))?;
    Ok((codes, pairs))
}

/// Reads the code list's 시도 from the current snapshot of `silver.legal_dong_code`.
pub(in crate::remote_lakehouse_job) async fn read_sido_calendar(
    catalog: &IcebergRestCatalog,
) -> anyhow::Result<SidoCalendar> {
    let (snapshot, pairs) = sido_heads(catalog).await?;
    let stage = crate::duckdb_parquet_stage::DuckDbParquetStage::open_reading_lakehouse(
        &std::env::temp_dir(),
        &crate::duckdb_parquet_stage::LakehouseRead::from_env()?,
    )?;
    // 시도 rows and 시군구-level rows: a single-tier city's 시도 is its one 시군구-level row.
    let rows = rows_at(
        &stage,
        &REFERENCE_LEGAL_DONG_CODE_SNAPSHOT,
        snapshot.snapshot_id,
        "ends_with(region_cd, '00000')",
    )?;
    let calendar = SidoCalendar::from_snapshot_rows(&rows)?;
    // Root ADR-0372: the 시도 pairs, so a harvest under codes a merger ended is read through them.
    let Some(snapshot) = pairs else {
        return Ok(calendar);
    };
    let changes = rows_at(
        &stage,
        &REFERENCE_LEGAL_DONG_CODE_CHANGE,
        snapshot.snapshot_id,
        "ends_with(old_code, '00000000') AND ends_with(new_code, '00000000')",
    )?;
    Ok(calendar.with_pairs(&changes))
}

/// The rows of `contract`'s table at `snapshot` that `filter` keeps, each column as text, read
/// through the stage: on the Lakekeeper catalog a table's files are read with the credential the
/// catalog vends for that table (root ADR-0624 P7), which the lane's own R2 reader is not (it
/// reaches the lane's Bronze and handoff prefixes only; incident: B1's land lanes on AWS,
/// 2026-12-03 20:41Z, could not read `silver.legal_dong_code`'s manifest lists).
fn rows_at(
    stage: &crate::duckdb_parquet_stage::DuckDbParquetStage,
    contract: &LakehouseTableContract,
    snapshot: i64,
    filter: &str,
) -> anyhow::Result<Vec<JsonMap<String, JsonValue>>> {
    let columns = contract
        .columns
        .iter()
        .map(|column| format!("CAST({0} AS VARCHAR) AS {0}", column.name))
        .collect::<Vec<_>>()
        .join(", ");
    let relation = crate::duckdb_parquet_stage::table_at(contract.table_name, snapshot)?;
    let mut statement = stage
        .connection()
        .prepare(&format!(
            "SELECT CAST(to_json(r) AS VARCHAR) FROM (SELECT {columns} FROM {relation} WHERE {filter}) r"
        ))
        .with_context(|| format!("DuckDB could not read {}", contract.table_name))?;
    let texts = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    texts
        .iter()
        .map(|text| serde_json::from_str(text).context("DuckDB wrote a row that is not JSON"))
        .collect()
}

/// Whether the table already holds the release: every object of it recorded, or an object of a
/// newer vintage recorded (never reverted to an older release).
pub(in crate::remote_lakehouse_job) fn decide(
    release: &LandRelease,
    candidates: &[Candidate],
    ingested: &BTreeSet<String>,
) -> Decision {
    if release
        .objects
        .iter()
        .all(|(_, object)| ingested.contains(&object.object_key))
    {
        return Decision::Unchanged("already_loaded");
    }
    if candidates.iter().any(|candidate| {
        candidate.vintage > release.vintage && ingested.contains(&candidate.object.object_key)
    }) {
        return Decision::Unchanged("newer_release_loaded");
    }
    Decision::ExportAndLoad
}

/// The environment of one object's export (`land_use_silver_export`'s `<prefix>_*` names).
pub(in crate::remote_lakehouse_job) fn export_environment(
    env_prefix: &str,
    object: &LedgerObject,
    handoff_key: &str,
    source_snapshot_id: &str,
    summary_path: &Path,
) -> Vec<(String, String)> {
    [
        ("INPUT_OBJECT_KEY", object.object_key.clone()),
        ("OUTPUT_OBJECT_KEY", handoff_key.to_owned()),
        ("SOURCE_SNAPSHOT_ID", source_snapshot_id.to_owned()),
        ("SUMMARY_PATH", summary_path.to_string_lossy().into_owned()),
    ]
    .into_iter()
    .map(|(name, value)| (format!("{env_prefix}_{name}"), value))
    .collect()
}

/// The rows one export reports: `Some` for a conversion, `None` when the handoff was already in
/// the bucket (the summary then has no counts). Refuses a summary of another snapshot id.
pub(in crate::remote_lakehouse_job) fn export_rows(
    raw: &str,
    source_snapshot_id: &str,
) -> anyhow::Result<Option<u64>> {
    let summary: serde_json::Value =
        serde_json::from_str(raw).context("the export summary is not JSON")?;
    ensure!(
        summary["source"]["source_snapshot_id"].as_str() == Some(source_snapshot_id),
        "the export summary names another source_snapshot_id"
    );
    match summary["outcome"].as_str() {
        Some("converted") => Ok(Some(
            summary["output"]["row_count"]
                .as_u64()
                .context("a conversion summary counts its rows")?,
        )),
        Some("already_present") => Ok(None),
        other => bail!("the export summary's outcome is {other:?}"),
    }
}

/// The peak resident memory an export's child reports in its summary (`performance`), if it
/// measured one (a conversion on Linux).
pub(in crate::remote_lakehouse_job) fn export_peak(raw: &str) -> Option<u64> {
    serde_json::from_str::<serde_json::Value>(raw).ok()?["performance"]["memory_peak_bytes"]
        .as_u64()
}

/// Reads every object of the source with its settled reading's member names (bounded).
pub(in crate::remote_lakehouse_job) async fn read_measured(
    pool: &PgPool,
    source: &str,
) -> anyhow::Result<Vec<MeasuredObject>> {
    let rows = sqlx::query(
        "SELECT b.id::text AS id, s.slug, b.object_key, b.snapshot_date, b.provider_updated_at,
                b.size_bytes, b.checksum_sha256, m.outcome, member.member_name
         FROM catalog.bronze_object b
         JOIN catalog.source_catalog s ON s.id = b.source_catalog_id
         LEFT JOIN catalog.bronze_object_measurement m
                ON m.bronze_object_id = b.id AND m.outcome <> 'failed'
         LEFT JOIN catalog.bronze_object_member member ON member.measurement_id = m.id
         WHERE s.slug = $1
         ORDER BY b.object_key, b.id, member.member_index
         LIMIT $2",
    )
    .bind(source)
    .bind(MAX_MEMBER_ROWS + 1)
    .fetch_all(pool)
    .await
    .context("cannot read the Bronze ledger and its ZIP members")?;
    ensure!(
        i64::try_from(rows.len())? <= MAX_MEMBER_ROWS,
        "{source} holds more than {MAX_MEMBER_ROWS} ledger member rows"
    );
    let mut objects: BTreeMap<String, MeasuredObject> = BTreeMap::new();
    for row in &rows {
        let id: String = row.try_get("id")?;
        let member: Option<String> = row.try_get("member_name")?;
        let measured = match objects.entry(id) {
            Entry::Occupied(found) => found.into_mut(),
            Entry::Vacant(slot) => {
                let outcome: Option<String> = row.try_get("outcome")?;
                let reading = match outcome.as_deref() {
                    None => Reading::Unmeasured,
                    Some("zip") => Reading::Zip(Vec::new()),
                    Some("not_zip" | "unreadable") => Reading::NotLoadable,
                    Some(other) => bail!("unknown settled measurement outcome {other:?}"),
                };
                let object = LedgerObject {
                    slug: row.try_get("slug")?,
                    object_key: row.try_get("object_key")?,
                    snapshot_date: row.try_get("snapshot_date")?,
                    provider_updated_at: row.try_get("provider_updated_at")?,
                    size_bytes: u64::try_from(row.try_get::<i64, _>("size_bytes")?)?,
                    checksum_sha256: row.try_get("checksum_sha256")?,
                };
                slot.insert(MeasuredObject { object, reading })
            }
        };
        if let (Some(member), Reading::Zip(members)) = (member, &mut measured.reading) {
            members.push(member);
        }
    }
    Ok(objects.into_values().collect())
}

/// Runs `export` over every region, in region order of the result. The regions are independent
/// exports (one child each: the transfer history's 17 took 60 minutes one after another on
/// 2026-10-11, 61 minutes of CPU at a 296 MB peak).
///
/// The regions share the worker share of what this process may still allocate
/// ([`process_memory::available_bytes`]: on ECS the task's limit from its metadata endpoint, less
/// what its containers use). What a region needs is measured, not written: the smallest run first,
/// alone, until one child reports its peak; that peak ([`process_memory::process_peak_bytes`], in its summary) over its
/// object's bytes is the ratio every other region's bytes are scaled by (the largest ratio measured
/// so far, as each export ends). The rest go largest first: a region starts while a core is free and
/// its need fits beside the needs of those running, or alone when none runs, and its child holds
/// its engine to that need ([`process_memory::SHARE_ENV`]). W138 (2026-12-11): a land-use-plan
/// edition took four hours on a 4-vCPU task, its 17 regions one after another, because the cgroup
/// peak that sized them before reads nothing on Fargate.
///
/// Without a known budget or a measured peak (a platform that publishes neither) they run one at a
/// time, as they always could. A region whose export fails while others run runs again alone once
/// the rest are done; a failure alone fails the release.
pub(in crate::remote_lakehouse_job) fn export_side_by_side<T: Sync, R: Send>(
    items: &[T],
    lane: &str,
    size: impl Fn(&T) -> u64,
    export: impl Fn(&T, Option<u64>) -> anyhow::Result<(R, Option<u64>)> + Sync,
) -> anyhow::Result<Vec<R>> {
    let sizes: Vec<u64> = items.iter().map(size).collect();
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(sizes[index]));
    let budget = crate::process_memory::available_bytes().map(crate::process_memory::worker_share);
    // Alone, smallest first, until one export measures its peak (a handoff already in the bucket
    // measures none) or none is left.
    let mut alone: Vec<(usize, R)> = Vec::new();
    let mut measured = None;
    while measured.is_none() || budget.is_none() {
        let Some(index) = order.pop() else { break };
        let (exported, peak) = export(&items[index], budget)?;
        alone.push((index, exported));
        if measured.is_none() {
            measured = peak.map(|peak| Measured {
                peak,
                bytes: sizes[index].max(1),
            });
        }
    }
    let (Some(budget), Some(measured)) = (budget, measured) else {
        println!(
            "silver-refresh lane={lane}: exported {} regions one at a time (budget {budget:?} bytes, no measured peak or no known limit)",
            alone.len()
        );
        alone.sort_by_key(|(index, _)| *index);
        return Ok(alone.into_iter().map(|(_, exported)| exported).collect());
    };
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    println!(
        "silver-refresh lane={lane}: exporting {} more regions side by side on up to {cores} cores within {budget} bytes ({} bytes of peak per {} object bytes measured)",
        order.len(),
        measured.peak,
        measured.bytes
    );
    let pool = std::sync::Mutex::new(Pool {
        waiting: order,
        measured,
        used: 0,
        running: Vec::new(),
        beside: vec![false; items.len()],
        failed_alone: false,
    });
    let turn = std::sync::Condvar::new();
    let results: Vec<std::sync::Mutex<Option<anyhow::Result<R>>>> =
        items.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..cores.min(items.len()) {
            scope.spawn(|| {
                while let Some((index, need)) = take_turn(&pool, &turn, &sizes, budget) {
                    let outcome = export(&items[index], Some(need));
                    let Ok(mut state) = pool.lock() else { return };
                    state.used -= need;
                    state.running.retain(|&running| running != index);
                    let outcome = outcome.map(|(exported, peak)| {
                        if let Some(peak) = peak {
                            state.measured = state.measured.larger(Measured {
                                peak,
                                bytes: sizes[index].max(1),
                            });
                        }
                        exported
                    });
                    if outcome.is_err() && !state.beside[index] {
                        state.failed_alone = true;
                    }
                    if let Ok(mut slot) = results[index].lock() {
                        *slot = Some(outcome);
                    }
                    drop(state);
                    turn.notify_all();
                }
            });
        }
    });
    let pool = pool
        .into_inner()
        .map_err(|_| anyhow::anyhow!("a region export worker panicked"))?;
    for (index, exported) in alone {
        if let Ok(mut slot) = results[index].lock() {
            *slot = Some(Ok(exported));
        }
    }
    let mut done = Vec::with_capacity(items.len());
    for (index, slot) in results.into_iter().enumerate() {
        let outcome = slot
            .into_inner()
            .map_err(|_| anyhow::anyhow!("a region export worker panicked"))?;
        done.push(match outcome {
            Some(Ok(exported)) => exported,
            Some(Err(error)) if pool.beside[index] && !pool.failed_alone => {
                println!(
                    "silver-refresh lane={lane}: region {index} failed beside others, exporting it again alone: {error:#}"
                );
                export(&items[index], Some(budget))?.0
            }
            Some(Err(error)) => return Err(error),
            // Not started: a failure alone stopped the exports and is returned in its place.
            None => bail!("lane {lane}: a region export did not run after another failed alone"),
        });
    }
    Ok(done)
}

/// One export's measured peak and its object's bytes: the ratio a region's need is scaled by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::remote_lakehouse_job) struct Measured {
    pub(in crate::remote_lakehouse_job) peak: u64,
    pub(in crate::remote_lakehouse_job) bytes: u64,
}

impl Measured {
    /// The bytes a region of `bytes` object bytes needs at this ratio, at most `budget`.
    pub(in crate::remote_lakehouse_job) fn need(self, bytes: u64, budget: u64) -> u64 {
        let need = u128::from(self.peak) * u128::from(bytes) / u128::from(self.bytes.max(1));
        u64::try_from(need).unwrap_or(budget).min(budget)
    }

    /// The one of the two with the larger ratio (the more memory per object byte).
    pub(in crate::remote_lakehouse_job) fn larger(self, other: Self) -> Self {
        let mine = u128::from(self.peak) * u128::from(other.bytes);
        let theirs = u128::from(other.peak) * u128::from(self.bytes);
        if theirs > mine {
            other
        } else {
            self
        }
    }
}

/// The regions not started (largest first), the ratio measured so far, the needs of those running,
/// and which ran beside another.
struct Pool {
    waiting: Vec<usize>,
    measured: Measured,
    used: u64,
    running: Vec<usize>,
    beside: Vec<bool>,
    failed_alone: bool,
}

/// The next region to export and its need, once that fits beside those running (or none runs);
/// `None` when none is left or a failure alone stopped the exports.
fn take_turn(
    pool: &std::sync::Mutex<Pool>,
    turn: &std::sync::Condvar,
    sizes: &[u64],
    budget: u64,
) -> Option<(usize, u64)> {
    let mut state = pool.lock().ok()?;
    loop {
        if state.failed_alone || state.waiting.is_empty() {
            return None;
        }
        let measured = state.measured;
        let fits = state.waiting.iter().position(|&index| {
            state.running.is_empty() || state.used + measured.need(sizes[index], budget) <= budget
        });
        if let Some(position) = fits {
            let index = state.waiting.remove(position);
            let need = measured.need(sizes[index], budget);
            state.used += need;
            state.running.push(index);
            if state.running.len() > 1 {
                let running = state.running.clone();
                for other in running {
                    state.beside[other] = true;
                }
            }
            return Some((index, need));
        }
        state = turn.wait(state).ok()?;
    }
}

/// Exports and loads a release `decide` found the table lacks; returns the rows the loads hold and
/// what the run did: `ExportAndLoad` when `main` holds the release now, `LoadInProgress` when the
/// deadline passed before every batch was staged, `CompareInProgress` when a compare stopped at it
/// with buckets left; the next run resumes either (root ADR-0318, ADR-0391).
pub(in crate::remote_lakehouse_job) async fn load(
    contract: &LaneContract,
    rule: &LandRule,
    release: &LandRelease,
    runtime: &Runtime,
    catalog: &IcebergRestCatalog,
) -> anyhow::Result<(u64, Decision)> {
    let ExportKind::Land { env_prefix } = contract.kind else {
        bail!("a land release runs a land export");
    };
    let identity = release.source_snapshot_id(rule)?;
    let lane = contract.lane.id();
    runtime.reset_work()?;
    let work = runtime.work();
    let export_region = |(region, object): &(String, LedgerObject),
                         share: Option<u64>|
     -> anyhow::Result<((String, Option<u64>), Option<u64>)> {
        let handoff = rule.handoff_key(object)?;
        let summary = work.join(format!("export-summary-{region}.json"));
        println!(
            "silver-refresh lane={lane} release={} region={region}: exporting {} to {handoff} (memory share {share:?} bytes)",
            release.vintage, object.object_key
        );
        let mut environment = export_environment(env_prefix, object, &handoff, &identity, &summary);
        if let Some(share) = share {
            environment.push((
                crate::process_memory::SHARE_ENV.to_owned(),
                share.to_string(),
            ));
        }
        execute::export(runtime, contract, &environment)?;
        let raw = std::fs::read_to_string(&summary)
            .with_context(|| format!("the export left no {}", summary.display()))?;
        Ok(((handoff, export_rows(&raw, &identity)?), export_peak(&raw)))
    };
    let handoffs = export_side_by_side(
        &release.objects,
        lane,
        |(_, object)| object.size_bytes,
        export_region,
    )?;
    let bucket = super::super::required_lookup(
        &mut |name: &str| settings::one(name).ok().flatten(),
        "FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET",
    )?;
    let evidence_name = format!("{lane}-{}", release.vintage);
    // Root ADR-0599: no load branch and no Spark. The handoffs are read where they are, the
    // release is compared from a local copy, and its changes are one commit.
    let urls: Vec<String> = handoffs
        .iter()
        .map(|(key, _)| format!("s3://{bucket}/{key}"))
        .collect();
    let objects = release.object_keys();
    let evidence: Vec<String> = release
        .objects
        .iter()
        .map(|(region, _)| format!("export-summary-{region}.json"))
        .collect();
    let release_rows = super::append_on_duckdb(
        contract,
        runtime,
        catalog,
        &duckdb_release::Release {
            identity: &identity,
            objects: &objects,
            handoffs: &urls,
            // Known only when every handoff was converted by this run.
            expected_rows: handoffs.iter().map(|(_, converted)| *converted).sum(),
        },
        &evidence_name,
        evidence,
    )
    .await?;
    runtime.reset_work()?;
    Ok((release_rows, Decision::ExportAndLoad))
}

/// The newest complete release ([`select_all`]'s last): what the selection tests read.
#[cfg(test)]
pub(in crate::remote_lakehouse_job) fn select(
    rule: &LandRule,
    candidates: &[Candidate],
    sido: Option<&SidoCalendar>,
) -> anyhow::Result<LandRelease> {
    select_all(rule, candidates, sido)?
        .pop()
        .context("the ledger holds no complete release")
}
