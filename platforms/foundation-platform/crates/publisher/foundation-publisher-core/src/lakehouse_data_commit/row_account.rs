//! What became of the rows a load read, per 시도: every append says it (2026-12-16
//! addendum 3; owner rule: no hand numbers, no exceptions).
//!
//! A load counts, per group, the rows (or, for a lane that aggregates, the keys) it read, the rows it
//! dropped under each [`Reason`], and the current rows of the table its rows replace. [`DataAppend`]
//! cannot be built without one, and the commit records it on the table's Dagster materialization
//! (`row_account`, through `pipes::record`, every commit of a run summed). The table's
//! `contract_rows_by_sido` check (`table_health.account_verdict`) then counts the table itself and
//! holds every group to it exactly:
//!
//! `now = before − replaced + read − Σ dropped`
//!
//! where `before` is the group's rows at the check's previous evaluation, when that evaluation counted
//! the rows the run started from (`from_snapshots`; a load no check followed leaves none to hold the
//! next one to). A load that replaces the
//! whole table ([`RowAccount::replacing_all`]) has `replaced = before` for every group, and a group it
//! did not read must be empty. A group the account does not name must not have changed. Any
//! difference fails the check: there is no threshold.
//!
//! It also says what those rows held: per column a number or a day is read into, how many cells the source
//! wrote in and how many of them gave no value ([`Cells`], held to the column's own past by the lane's
//! `values_read` check, `findings.py`), and per group the newest day they are as of, which the commit keeps on the
//! table ([`AS_OF_PROPERTY`]).
//!
//! [`DataAppend`]: super::DataAppend

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, PoisonError};

use anyhow::ensure;
use lakehouse_domain::LakehouseTableContract;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The first of [`SIDO_COLUMNS`] `contract` has.
fn sido_column(contract: &LakehouseTableContract) -> Option<&'static str> {
    SIDO_COLUMNS
        .into_iter()
        .find(|name| contract.columns.iter().any(|column| column.name == *name))
}

/// The materialization metadata entry of a table's account.
pub const ROW_ACCOUNT: &str = "row_account";
/// Where an account, and a converter's summary, says its [`Cells`].
pub const UNREAD_VALUES: &str = "unread_values";
/// The table property of the newest day a group's rows are as of, `YYYY-MM` or `YYYY-MM-DD`: this and the
/// group. A document reads it to say what day it is as of.
pub const AS_OF_PROPERTY: &str = "foundation.as-of.";
/// The group of a table that has no code column (`table_health.WHOLE`).
pub const WHOLE: &str = "all";
/// The group of a row whose code is empty (`table_health.NONE`).
pub const NONE: &str = "none";

/// The code columns a table's 시도 is read from, the first the table has (`render-data-contracts.py`
/// `SIDO_COLUMNS`; the check refuses an account by another column).
pub const SIDO_COLUMNS: [&str; 4] = ["pnu", "legal_dong_code", "sigungu_code", "sido_code"];

/// Why a load did not keep a row it read: a name in the code, or one a converter's summary gives
/// under its `rejected_row_reasons`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reason(Cow<'static, str>);

impl Reason {
    /// The PNU resolver placed the row nowhere and the table keeps only placed rows.
    pub const UNRESOLVED_PNU: Self = Self(Cow::Borrowed("unresolved_pnu"));
    /// Another row of the read had the same key, and the table keeps one row per key.
    pub const DUPLICATE_KEY: Self = Self(Cow::Borrowed("duplicate_key"));
    /// A line of the source file held no row.
    pub const BLANK_LINE: Self = Self(Cow::Borrowed("blank_line"));
    /// The table holds what the row's release speaks for in a newer edition.
    pub const NEWER_EDITION_HELD: Self = Self(Cow::Borrowed("newer_edition_held"));

    /// A rule of the load's own, under the name the load gives it.
    #[must_use]
    pub const fn rule(name: &'static str) -> Self {
        Self(Cow::Borrowed(name))
    }

    /// A reason a converter's summary names (its `rejected_row_reasons`).
    #[must_use]
    pub fn named(name: &str) -> Self {
        Self(Cow::Owned(name.to_owned()))
    }

    /// The reason's name in the metadata.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0
    }
}

/// Rows a step before the load read and did not pass on: their code (the 시도 is read from it;
/// `None` for rows that had none to read), the reason and how many.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unkept {
    /// The code column's value the rows had, if any.
    pub code: Option<String>,
    /// Why they were not passed on.
    pub reason: Reason,
    /// How many.
    pub rows: u64,
}

/// The cells of one column the source wrote in, and those of them no value was read from.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Cells {
    /// Cells the source wrote in.
    pub written: u64,
    /// Those of them no value was read from.
    pub unread: u64,
}

/// What a step before the load says of the rows it read, beside the ones it passed on.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Said {
    /// The rows it did not pass on.
    pub unkept: Vec<Unkept>,
    /// What it read, per column.
    pub cells: BTreeMap<String, Cells>,
}

impl Said {
    /// Adds what another step of the same load said.
    pub fn add(&mut self, other: Self) {
        self.unkept.extend(other.unkept);
        add_cells(&mut self.cells, &other.cells);
    }
}

/// Adds `more` to `cells`, column by column.
pub fn add_cells(cells: &mut BTreeMap<String, Cells>, more: &BTreeMap<String, Cells>) {
    for (column, found) in more {
        let mine = cells.entry(column.clone()).or_default();
        mine.written += found.written;
        mine.unread += found.unread;
    }
}

/// What a load counts its flow in: rows, or the keys of a lane that aggregates rows into keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// One output row per kept input row.
    Rows,
    /// One output row per kept input key.
    Keys,
}

impl Unit {
    const fn name(self) -> &'static str {
        match self {
            Self::Rows => "rows",
            Self::Keys => "keys",
        }
    }
}

/// One group's flow.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Flow {
    read: u64,
    dropped: BTreeMap<Reason, u64>,
    replaced: u64,
}

/// What became of the rows a load read, per group (the module's doc). Built only by its
/// constructors, so an append that does not say it cannot be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowAccount {
    unit: Unit,
    property: Option<String>,
    whole: bool,
    /// The snapshots that hold the rows the run's first commit of the table found, newest first (the
    /// head, and what compactions since only rewrote); none of an empty table (a new one, or a declared
    /// rebuild made again empty), whose `before` is nothing, whatever the check's previous evaluation
    /// counted. `None` until the commit ([`record`]).
    from: Option<Vec<i64>>,
    groups: BTreeMap<String, Flow>,
    cells: BTreeMap<String, Cells>,
    /// Per group, the newest day its rows read are as of.
    as_of: BTreeMap<String, String>,
}

impl RowAccount {
    /// An account of a load that changes the rows of the groups it names and replaces
    /// [`Self::replaced`] of their current rows; `property` is the table's code column the groups
    /// are cut by (the contract's `rows_by_sido` property), `None` for a table of one group.
    #[must_use]
    pub fn changing(unit: Unit, property: Option<&str>) -> Self {
        Self {
            unit,
            property: property.map(str::to_owned),
            whole: false,
            from: None,
            groups: BTreeMap::new(),
            cells: BTreeMap::new(),
            as_of: BTreeMap::new(),
        }
    }

    /// An account of a load whose rows are the whole table afterwards: every current row is
    /// replaced, and a group it did not read must be empty.
    #[must_use]
    pub fn replacing_all(unit: Unit, property: Option<&str>) -> Self {
        Self {
            whole: true,
            ..Self::changing(unit, property)
        }
    }

    /// [`Self::changing`] of `contract`'s table, by its 시도 column ([`SIDO_COLUMNS`]).
    #[must_use]
    pub fn changing_of(unit: Unit, contract: &LakehouseTableContract) -> Self {
        Self::changing(unit, sido_column(contract))
    }

    /// [`Self::replacing_all`] of `contract`'s table, by its 시도 column.
    #[must_use]
    pub fn replacing_all_of(unit: Unit, contract: &LakehouseTableContract) -> Self {
        Self::replacing_all(unit, sido_column(contract))
    }

    /// The SQL of a row's group (`table_health.group_of`), for a load that counts in SQL.
    #[must_use]
    pub fn group_sql(&self) -> String {
        self.property.as_deref().map_or_else(
            || format!("'{WHOLE}'"),
            |column| {
                format!(
                    "coalesce(nullif(substr(CAST(\"{column}\" AS VARCHAR), 1, 2), ''), '{NONE}')"
                )
            },
        )
    }

    /// Counts `unkept` as read and dropped, each under its reason.
    pub fn unkept(&mut self, unkept: &[Unkept]) -> &mut Self {
        for rows in unkept {
            let group = self.group_of(rows.code.as_deref());
            self.read(&group, rows.rows)
                .dropped(&group, rows.reason.clone(), rows.rows);
        }
        self
    }

    /// Counts `cells`, what the rows read held per column.
    pub fn cells(&mut self, cells: &BTreeMap<String, Cells>) -> &mut Self {
        add_cells(&mut self.cells, cells);
        self
    }

    /// The rows read of `group` are as of `day` (`YYYY-MM` or `YYYY-MM-DD`); the newest day said stays.
    pub fn as_of(&mut self, group: &str, day: &str) -> &mut Self {
        let newest = self.as_of.entry(group.to_owned()).or_default();
        if day > newest.as_str() {
            day.clone_into(newest);
        }
        self
    }

    /// The days newer than the ones `held`, the table's properties, as properties: an older release loaded
    /// late takes nothing back. The rows with no code to read a group from have no reader.
    pub(super) fn newer_days(&self, held: &HashMap<String, String>) -> Vec<(String, String)> {
        self.as_of
            .iter()
            .filter(|(group, _)| *group != NONE)
            .map(|(group, day)| (format!("{AS_OF_PROPERTY}{group}"), day.clone()))
            .filter(|(property, day)| held.get(property).is_none_or(|held| held < day))
            .collect()
    }

    /// Reads `counts` ({group: rows}) as read.
    pub fn read_all(&mut self, counts: &BTreeMap<String, u64>) -> &mut Self {
        for (group, rows) in counts {
            self.read(group, *rows);
        }
        self
    }

    /// Reads `counts` ({group: rows}) as dropped for `reason`.
    pub fn dropped_all(&mut self, reason: Reason, counts: &BTreeMap<String, u64>) -> &mut Self {
        for (group, rows) in counts {
            self.dropped(group, reason.clone(), *rows);
        }
        self
    }

    /// Reads `counts` ({group: rows}) as replaced.
    pub fn replaced_all(&mut self, counts: &BTreeMap<String, u64>) -> &mut Self {
        for (group, rows) in counts {
            self.replaced(group, *rows);
        }
        self
    }

    /// The group of a row whose code column holds `code` (`table_health.group_of`).
    #[must_use]
    pub fn group_of(&self, code: Option<&str>) -> String {
        if self.property.is_none() {
            return WHOLE.to_owned();
        }
        let prefix: String = code.unwrap_or_default().chars().take(2).collect();
        if prefix.is_empty() {
            NONE.to_owned()
        } else {
            prefix
        }
    }

    /// `rows` of `group` were read.
    pub fn read(&mut self, group: &str, rows: u64) -> &mut Self {
        self.flow(group).read += rows;
        self
    }

    /// `rows` of `group` that were read were dropped for `reason`.
    pub fn dropped(&mut self, group: &str, reason: Reason, rows: u64) -> &mut Self {
        if rows > 0 {
            *self.flow(group).dropped.entry(reason).or_default() += rows;
        }
        self
    }

    /// `rows` current rows of `group` are replaced by what was kept of the read (a load that
    /// rebuilds part of a group: the head's current rows of that part).
    pub fn replaced(&mut self, group: &str, rows: u64) -> &mut Self {
        self.flow(group).replaced += rows;
        self
    }

    fn flow(&mut self, group: &str) -> &mut Flow {
        self.groups.entry(group.to_owned()).or_default()
    }

    /// Adds `other`, an account of a later commit of the same table in the same run.
    ///
    /// # Errors
    /// The two count in another unit or by another column.
    pub fn absorb(&mut self, other: &Self) -> anyhow::Result<()> {
        ensure!(
            self.unit == other.unit && self.property == other.property,
            "two commits of one run account for a table in another unit or by another column"
        );
        if other.whole {
            *self = Self {
                from: self.from.clone(),
                ..other.clone()
            };
            return Ok(());
        }
        for (group, flow) in &other.groups {
            let mine = self.flow(group);
            mine.read += flow.read;
            mine.replaced += flow.replaced;
            for (reason, rows) in &flow.dropped {
                *mine.dropped.entry(reason.clone()).or_default() += rows;
            }
        }
        self.cells(&other.cells);
        for (group, day) in &other.as_of {
            self.as_of(group, day);
        }
        Ok(())
    }

    /// The metadata value.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let groups: serde_json::Map<String, Value> = self
            .groups
            .iter()
            .map(|(group, flow)| {
                let dropped: serde_json::Map<String, Value> = flow
                    .dropped
                    .iter()
                    .map(|(reason, rows)| (reason.name().to_owned(), json!(rows)))
                    .collect();
                (
                    group.clone(),
                    json!({"read": flow.read, "dropped": dropped, "replaced": flow.replaced}),
                )
            })
            .collect();
        json!({
            "unit": self.unit.name(),
            "property": self.property,
            "whole": self.whole,
            "from_empty": self.from.as_ref().is_some_and(Vec::is_empty),
            "from_snapshots": self.from.as_ref().map(|from| from.iter().map(i64::to_string).collect::<Vec<_>>()),
            "groups": groups,
            UNREAD_VALUES: self.cells,
            "as_of": self.as_of,
        })
    }
}

/// The accounts of the run's commits so far, per table.
static RUN: Mutex<BTreeMap<String, RowAccount>> = Mutex::new(BTreeMap::new());

/// Adds `account` to what the run's commits of `table` accounted for, and records the sum on the
/// table's materialization; `from`: the snapshots that hold the rows the commit found.
///
/// # Errors
/// What [`RowAccount::absorb`] refuses.
pub(super) fn record(table: &str, account: &RowAccount, from: Vec<i64>) -> anyhow::Result<()> {
    let mut run = RUN.lock().unwrap_or_else(PoisonError::into_inner);
    let sum = match run.get_mut(table) {
        Some(held) => {
            held.absorb(account)?;
            held.clone()
        }
        None => {
            let first = RowAccount {
                from: Some(from),
                ..account.clone()
            };
            run.insert(table.to_owned(), first.clone());
            first
        }
    };
    crate::pipes::record(table, [(ROW_ACCOUNT.to_owned(), sum.to_json())]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_names_its_unit_column_and_every_group_s_flow() {
        let mut account = RowAccount::changing(Unit::Rows, Some("pnu"));
        let group = account.group_of(Some("9999910100100010000"));
        account
            .read(&group, 10)
            .dropped(&group, Reason::UNRESOLVED_PNU, 2)
            .dropped(&group, Reason::DUPLICATE_KEY, 0)
            .replaced(&group, 3);
        assert_eq!(account.group_of(Some("")), NONE);
        assert_eq!(
            account.to_json(),
            json!({"unit": "rows", "property": "pnu", "whole": false, "from_empty": false,
                   "from_snapshots": null,
                   "groups": {"99": {"read": 10, "dropped": {"unresolved_pnu": 2}, "replaced": 3}},
                   "unread_values": {}, "as_of": {}})
        );
        assert_eq!(
            RowAccount::replacing_all(Unit::Keys, None).group_of(Some("11")),
            WHOLE
        );
    }

    #[test]
    fn a_run_s_commits_of_one_table_are_summed_and_a_whole_one_starts_over() {
        let mut first = RowAccount::changing(Unit::Rows, Some("pnu"));
        first.read("11", 4).replaced("11", 1);
        let mut second = RowAccount::changing(Unit::Rows, Some("pnu"));
        second
            .read("11", 1)
            .read("26", 2)
            .dropped("26", Reason::rule("not_a_parcel"), 1);
        first.absorb(&second).unwrap();
        assert_eq!(
            first.to_json()["groups"],
            json!({"11": {"read": 5, "dropped": {}, "replaced": 1},
                   "26": {"read": 2, "dropped": {"not_a_parcel": 1}, "replaced": 0}})
        );
        let whole = RowAccount::replacing_all(Unit::Rows, Some("pnu"));
        first.absorb(&whole).unwrap();
        assert_eq!(first, whole);
        assert!(first
            .absorb(&RowAccount::changing(Unit::Keys, Some("pnu")))
            .is_err());
    }

    #[test]
    fn a_run_s_cells_are_summed_and_only_a_newer_day_reaches_the_table() {
        let area =
            |written, unread| BTreeMap::from([("area_m2".to_owned(), Cells { written, unread })]);
        let mut first = RowAccount::changing(Unit::Rows, Some("pnu"));
        first
            .cells(&area(10, 1))
            .as_of("99", "2025-12")
            .as_of("98", "2025-12")
            .as_of(NONE, "2025-12");
        let mut second = RowAccount::changing(Unit::Rows, Some("pnu"));
        second.cells(&area(5, 0)).as_of("99", "2025-11");
        first.absorb(&second).unwrap();
        let said = first.to_json();
        assert_eq!(
            said["unread_values"],
            json!({"area_m2": {"written": 15, "unread": 1}})
        );
        assert_eq!(
            said["as_of"],
            json!({"98": "2025-12", "99": "2025-12", "none": "2025-12"})
        );
        let held = HashMap::from([
            (format!("{AS_OF_PROPERTY}98"), "2026-01".to_owned()),
            (format!("{AS_OF_PROPERTY}99"), "2025-11".to_owned()),
        ]);
        assert_eq!(
            first.newer_days(&held),
            [(format!("{AS_OF_PROPERTY}99"), "2025-12".to_owned())]
        );
    }
}
