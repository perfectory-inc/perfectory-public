//! The release mark: which snapshot of each table a reader reads, said in one place.
//!
//! A lane writes its tables one commit at a time, so between the first and the last some hold the new rows and some the
//! old. A reader therefore reads the snapshots the mark names: one property ([`RELEASE_PROPERTY`]) of the first table of
//! the lane's set ([`released_with`]), moved by one commit after every table of the set stands
//! (`foundation_publisher_core::table_release`). A run that stops before that leaves every reader where it was, and
//! readers go back to the edition before by one commit more ([`Release::back`]).
//!
//! - [`IcebergRestCatalog`]'s loads show a reader each table at its marked snapshot (`view_release`), so no reader asks
//!   where to read. The lane that writes the set sees its tables as they are, and [`IcebergRestCatalog::as_stored`] shows
//!   any of them so.
//! - A table of the set the mark does not name held nothing when it moved, and reads so. A set is born with a mark that
//!   names none, so its first rows too are read once all of it stands. A set with no mark is read as the catalog holds it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use lakehouse_domain::{
    history_of, released_with, LakehouseError, LakehouseTableContract, TableName,
    CURRENT_OF_PROPERTY, CURRENT_SNAPSHOT_PROPERTY, RELEASE_PROPERTY,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    candidate, main_head, main_history, rebuild, same_rows, CandidateBranches, IcebergRefMetadata,
    IcebergRestCatalog, IcebergSnapshotSummary, IcebergTableMetadata, RebuildBranches,
};

/// What a reader reads of one table.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Stands {
    /// The commit that last moved its rows ([`super::rows_head`]).
    pub log: i64,
    /// The snapshot of its current table that holds `log`'s current rows: none for a table that keeps
    /// no current table, or has not built it yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<i64>,
}

/// What a table's rows were built from, as far as a run finished.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Built {
    /// The newest day the rows of each group are as of: a 시도, or the whole of a table without a code column.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub as_of: BTreeMap<String, String>,
    /// The snapshot of each table they were read from.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tables: BTreeMap<String, i64>,
    /// The newest received record of each source that is in them.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub received: BTreeMap<String, String>,
    /// The code version every row was last judged under; empty where no run said it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
}

impl Built {
    /// What `self`, all a run found said, makes of `was`: what it does not say stands, and no day goes back.
    #[must_use]
    pub fn over(mut self, was: Option<&Self>) -> Self {
        let Some(was) = was else {
            return self;
        };
        for (group, day) in &was.as_of {
            let newest = self.as_of.entry(group.clone()).or_default();
            if *newest < *day {
                newest.clone_from(day);
            }
        }
        for (source, record) in &was.received {
            let said = self.received.entry(source.clone());
            said.or_insert_with(|| record.clone());
        }
        if self.tables.is_empty() {
            self.tables.clone_from(&was.tables);
        }
        if self.version.is_empty() {
            self.version.clone_from(&was.version);
        }
        self
    }
}

/// The tables of a set as one run left them.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ReleasedEdition {
    /// The run.
    pub run: String,
    /// Each table that has a snapshot.
    pub tables: BTreeMap<String, Stands>,
    /// What each was built from, so readers taken back to an edition are told what it holds.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub built: BTreeMap<String, Built>,
    /// Some regions of a table built a region at a time stand at another code or edition than the rest: what each reads
    /// is whole, the table is not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub part: bool,
}

/// The release mark of a set of tables.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Release {
    /// What readers read.
    #[serde(flatten)]
    pub edition: ReleasedEdition,
    /// The last whole one before it, whose snapshots are kept for the way back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<ReleasedEdition>,
    /// Readers were taken back to this edition: no run moves the mark until [`Self::on`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
}

/// Where each table's rows stand, whatever its current table's files are.
fn logs(tables: &BTreeMap<String, Stands>) -> impl Iterator<Item = (&String, i64)> {
    tables.iter().map(|(table, stands)| (table, stands.log))
}

impl Release {
    /// The mark once a run left the set's tables at `now`; `None` when it stays as it is.
    ///
    /// It stays when no table moved, and while it is held. Rows in other files, a first build of a
    /// current table, the last region of a table and what more it was built from make no edition where no row moved:
    /// the edition says so in place. The edition before is the last whole one: neither one this run made and moved on
    /// from, nor one built in part, nor the one a set is born with, which names no table, nor one that
    /// names a table the set no longer has, renamed or removed since.
    #[must_use]
    pub fn after(was: Option<Self>, now: ReleasedEdition) -> Option<Self> {
        let Some(was) = was else {
            return Some(Self {
                edition: now,
                before: None,
                held: false,
            });
        };
        if was.held {
            return None;
        }
        if logs(&was.edition.tables).eq(logs(&now.tables)) {
            let edition = ReleasedEdition {
                run: was.edition.run.clone(),
                // Rows that were whole once are: another run has only begun to build them anew.
                part: was.edition.part && now.part,
                ..now
            };
            return (edition != was.edition).then_some(Self { edition, ..was });
        }
        let whole = !was.edition.part && !was.edition.tables.is_empty();
        let back = if whole && was.edition.run != now.run {
            Some(was.edition)
        } else {
            was.before
        };
        Some(Self {
            before: back.filter(|edition| {
                let mut names = edition.tables.keys();
                names.all(|table| now.tables.contains_key(table))
            }),
            edition: now,
            held: false,
        })
    }

    /// The mark with readers back at the edition before, held there; `None` when it is held already.
    ///
    /// # Errors
    /// The reason, when the mark names no edition before.
    pub fn back(self) -> Result<Option<Self>, String> {
        if self.held {
            return Ok(None);
        }
        let run = self.edition.run;
        self.before
            .map(|edition| {
                Some(Self {
                    edition,
                    before: None,
                    held: true,
                })
            })
            .ok_or_else(|| format!("no edition before {run} is kept"))
    }

    /// The mark no longer held: the next move takes readers to where the tables stand. `None` when it is
    /// not held.
    #[must_use]
    pub fn on(self) -> Option<Self> {
        self.held.then_some(Self {
            held: false,
            ..self
        })
    }

    /// Where `table` stands in the edition whose rows its snapshot `pin` holds: the one readers read, or
    /// the one before it, which a reader that pinned before the mark moved still reads.
    fn at(&self, table: TableName, history: &[IcebergSnapshotSummary], pin: i64) -> Option<Stands> {
        std::iter::once(&self.edition)
            .chain(&self.before)
            .filter_map(|edition| edition.tables.get(table.as_str()))
            .find(|stands| same_rows(history, pin, stands.log))
            .copied()
    }

    /// The mark `first` carries, when it carries one.
    fn of(
        first: TableName,
        properties: &BTreeMap<String, String>,
    ) -> Result<Option<Self>, LakehouseError> {
        properties
            .get(RELEASE_PROPERTY)
            .map(|text| {
                serde_json::from_str(text).map_err(|error| {
                    LakehouseError::Upstream(format!(
                        "{first} property {RELEASE_PROPERTY} is no release mark: {error}"
                    ))
                })
            })
            .transpose()
    }
}

/// The marks a client has read, each under the table that carries it.
///
/// The first read of one holds for the client's life, which is a run's: whichever table of a set the
/// run asks for, and when, it reads one edition of them.
#[derive(Clone, Debug, Default)]
pub(super) struct Releases(Arc<Mutex<BTreeMap<TableName, Arc<Option<Release>>>>>);

impl Releases {
    fn read(&self, first: TableName) -> Option<Arc<Option<Release>>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&first)
            .cloned()
    }

    fn keep(&self, first: TableName, release: Option<Release>) -> Arc<Option<Release>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(first)
            .or_insert_with(|| Arc::new(release))
            .clone()
    }
}

/// `metadata` with `head` as its `main`; with no snapshot for `None`.
pub(super) fn stand_at(metadata: &mut IcebergTableMetadata, head: Option<i64>) {
    match head {
        Some(head) => {
            metadata.refs.insert(
                "main".to_owned(),
                IcebergRefMetadata {
                    snapshot_id: head,
                    kind: "branch".to_owned(),
                },
            );
        }
        None => {
            metadata.refs.remove("main");
        }
    }
    metadata.current_snapshot_id = head.map_or(Value::Null, Value::from);
}

/// `metadata` of `table` as a reader of `release` sees it: `main` at the snapshot the mark names, none
/// where it names none.
///
/// As the catalog holds it where only commits that move no row follow the marked one: the batches they
/// record are the table's.
fn view_release(
    table: TableName,
    metadata: &mut IcebergTableMetadata,
    release: &Release,
) -> Result<(), LakehouseError> {
    let history = history_of(table);
    let at = match release.edition.tables.get(history.as_str()) {
        Some(stands) if table != history => stands.current,
        Some(stands) => {
            if main_head(metadata)
                .is_some_and(|head| same_rows(&main_history(metadata), head, stands.log))
            {
                return Ok(());
            }
            Some(stands.log)
        }
        None => None,
    };
    if let Some(at) = at.filter(|at| !holds(metadata, *at)) {
        return Err(LakehouseError::Upstream(format!(
            "{table} no longer holds snapshot {at}, which its release mark ({}) names",
            release.edition.run
        )));
    }
    stand_at(metadata, at);
    Ok(())
}

/// The table that carries the mark of `table`'s set.
fn carrier(table: TableName) -> Result<TableName, LakehouseError> {
    Ok(released_with(table)?.first().copied().unwrap_or(table))
}

/// A table as the catalog holds it, for what moves its set's mark.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Stored {
    /// `main`'s lineage, newest first ([`IcebergRestCatalog::load_main_snapshot_history`]).
    pub history: Vec<IcebergSnapshotSummary>,
    /// A branch whose rows are on their way to `main`: a rebuild's that is not published, or, for a client
    /// that writes no candidate, a run's candidate. To a run that writes one, another run's is a dead one's.
    pub unpublished: Option<String>,
    /// Its properties.
    pub properties: BTreeMap<String, String>,
}

/// Whether the table still holds `snapshot`.
fn holds(metadata: &IcebergTableMetadata, snapshot: i64) -> bool {
    metadata
        .snapshots
        .iter()
        .any(|held| held.snapshot_id == snapshot)
}

impl IcebergRestCatalog {
    /// This client over the tables as the catalog holds them: neither a run's branch nor a release mark
    /// is seen as `main`. For what judges or moves a mark, and what checks the catalog itself.
    #[must_use]
    pub fn as_stored(&self) -> Self {
        Self {
            rebuilds: RebuildBranches::default(),
            candidates: CandidateBranches::default(),
            releases: None,
            ..self.clone()
        }
    }

    /// `table` as the catalog holds it, in one load; `None` when it does not exist.
    ///
    /// # Errors
    /// Returns `LakehouseError` when the catalog cannot be reached.
    pub async fn load_stored(&self, table: TableName) -> Result<Option<Stored>, LakehouseError> {
        Ok(self.load_table_as_stored(table).await?.map(|payload| {
            let metadata = &payload.metadata;
            let unpublished = rebuild::started(metadata).or_else(|| {
                self.candidates
                    .is_empty()
                    .then(|| candidate::standing(metadata))
                    .flatten()
            });
            Stored {
                history: main_history(metadata),
                unpublished: unpublished.map(str::to_owned),
                properties: metadata.properties.clone(),
            }
        }))
    }

    /// Whether this run writes `table`, or the table whose current rows it holds.
    fn writes(&self, table: TableName) -> bool {
        [table, history_of(table)].iter().any(|name| {
            self.candidates.branch_of(name.as_str()).is_some()
                || self.rebuilds.branch_of(name.as_str()).is_some()
        })
    }

    /// `metadata` of `table`, just loaded, as this client's reader sees it ([`view_release`]); as it is
    /// for a table this run writes.
    pub(super) async fn view_released(
        &self,
        table: TableName,
        metadata: &mut IcebergTableMetadata,
    ) -> Result<(), LakehouseError> {
        if self.writes(table) {
            return Ok(());
        }
        let release = self.release_of(table, Some(&*metadata)).await?;
        (*release)
            .as_ref()
            .map_or(Ok(()), |release| view_release(table, metadata, release))
    }

    /// The release mark of `table`'s set as this client reads it; `None` where the set has none yet, and
    /// for a client [as stored](Self::as_stored).
    ///
    /// # Errors
    /// Returns `LakehouseError` when the catalog cannot be reached or the mark is not one.
    pub async fn load_release(
        &self,
        table: TableName,
    ) -> Result<Arc<Option<Release>>, LakehouseError> {
        self.release_of(table, None).await
    }

    /// What the rows this client reads of `table` were built from; `None` where the mark does not say it.
    ///
    /// # Errors
    /// [`Self::load_release`]'s.
    pub async fn load_built(&self, table: TableName) -> Result<Option<Built>, LakehouseError> {
        let release = self.load_release(table).await?;
        Ok((*release).as_ref().and_then(|release| {
            release
                .edition
                .built
                .get(history_of(table).as_str())
                .cloned()
        }))
    }

    /// [`Self::load_release`], from `loaded` when it is the table that carries the mark.
    async fn release_of(
        &self,
        table: TableName,
        loaded: Option<&IcebergTableMetadata>,
    ) -> Result<Arc<Option<Release>>, LakehouseError> {
        let Some(releases) = &self.releases else {
            return Ok(Arc::default());
        };
        let first = carrier(table)?;
        if let Some(read) = releases.read(first) {
            return Ok(read);
        }
        let release = match loaded.filter(|_| first == table) {
            Some(metadata) => Release::of(first, &metadata.properties)?,
            None => match self.load_table_as_stored(first).await? {
                Some(payload) => Release::of(first, &payload.metadata.properties)?,
                None => None,
            },
        };
        Ok(releases.keep(first, release))
    }

    /// The snapshot of `parent`'s current table that holds `parent`'s current rows at its snapshot `pin`.
    ///
    /// As the release mark says of the edition `pin` is of ([`Release::at`]); for a set that has none, or
    /// a table this run writes, as the current table's last follow left it ([`Self::load_followed`]) when that
    /// stood at `pin`'s rows ([`same_rows`]). `Ok(None)` when `parent` keeps no current table, or it was
    /// never built, stands at other rows or does not exist: the reader reads `parent`'s rule over its
    /// history at `pin`.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached.
    pub async fn load_current_pin(
        &self,
        parent: &LakehouseTableContract,
        pin: i64,
    ) -> Result<Option<i64>, LakehouseError> {
        let table = parent.table_name;
        let Some(current) = parent.current_table() else {
            return Ok(None);
        };
        let release = if self.writes(table) {
            Arc::default()
        } else {
            self.load_release(table).await?
        };
        let marked = (*release).as_ref();
        let followed = match marked {
            Some(_) => None,
            None => self.load_followed(current.table_name).await?,
        };
        if marked.is_none() && followed.is_none() {
            return Ok(None);
        }
        let Some(history) = self.load_main_snapshot_history(table).await? else {
            return Ok(None);
        };
        Ok(marked
            .and_then(|release| release.at(table, &history, pin))
            .or_else(|| followed.filter(|stands| same_rows(&history, pin, stands.log)))
            .and_then(|stands| stands.current))
    }

    /// Where the last follow of `current` left it: the snapshot of its parent its rows stand at
    /// ([`CURRENT_OF_PROPERTY`]) and its own that holds them ([`CURRENT_SNAPSHOT_PROPERTY`]), or its newest where only
    /// commits that move no row came after: a compaction's files are read, and the ones before it can go. `None` when
    /// it was never built, holds that snapshot no more or does not exist.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached.
    pub async fn load_followed(
        &self,
        current: TableName,
    ) -> Result<Option<Stands>, LakehouseError> {
        let Some(payload) = self.load_table_response(current).await? else {
            return Ok(None);
        };
        let metadata = &payload.metadata;
        let property = |key: &str| {
            metadata
                .properties
                .get(key)
                .and_then(|value| value.parse::<i64>().ok())
        };
        Ok(property(CURRENT_OF_PROPERTY)
            .zip(property(CURRENT_SNAPSHOT_PROPERTY))
            .filter(|(_, snapshot)| holds(metadata, *snapshot))
            .map(|(log, snapshot)| Stands {
                log,
                current: main_head(metadata)
                    .filter(|head| same_rows(&main_history(metadata), *head, snapshot))
                    .or(Some(snapshot)),
            }))
    }

    /// Moves the release mark of `table`'s set to what `next` makes of the one it has, in one commit, and
    /// answers the mark the set has then and whether it moved; `next` answers `None` to leave it. A commit
    /// whose answer was lost is judged by the table afterwards.
    ///
    /// # Errors
    /// Returns `LakehouseError` when the table that carries the mark is missing, the mark is not one,
    /// `next` refuses, or the catalog refuses the commit.
    pub async fn move_release(
        &self,
        table: TableName,
        next: impl FnOnce(Option<Release>) -> Result<Option<Release>, String> + Send,
    ) -> Result<(Option<Release>, bool), LakehouseError> {
        let first = carrier(table)?;
        let missing = || LakehouseError::Upstream(format!("lakehouse table not found: {first}"));
        let metadata = self
            .load_table_as_stored(first)
            .await?
            .ok_or_else(missing)?
            .metadata;
        let was = Release::of(first, &metadata.properties)?;
        let moved = next(was.clone())
            .map_err(|reason| LakehouseError::Upstream(format!("{first}: {reason}")))?;
        let Some(moved) = moved else {
            return Ok((was, false));
        };
        let mark = serde_json::to_string(&moved)
            .map_err(|error| LakehouseError::Upstream(error.to_string()))?;
        let outcome = self
            .commit_table(
                first,
                json!({
                    "requirements": [{"type": "assert-ref-snapshot-id", "ref": "main",
                                      "snapshot-id": main_head(&metadata)}],
                    "updates": [{"action": "set-properties", "updates": {RELEASE_PROPERTY: &mark}}]
                }),
            )
            .await;
        if outcome.is_err() {
            let after = self
                .load_table_as_stored(first)
                .await?
                .ok_or_else(missing)?;
            if after.metadata.properties.get(RELEASE_PROPERTY) == Some(&mark) {
                return Ok((Some(moved), true));
            }
        }
        outcome.map(|()| (Some(moved), true))
    }
}

#[cfg(test)]
mod tests;
