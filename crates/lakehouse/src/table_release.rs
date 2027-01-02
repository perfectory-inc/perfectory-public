//! Where a set's release mark is moved: once every table of the set stands.
//!
//! A lane writes its tables one commit at a time, so readers read each table at the snapshot one mark names
//! (`lakehouse-infrastructure` `iceberg_rest_catalog/release.rs`). [`settle`] is what moves it, for the run that wrote the
//! tables ([`publish`]), for the deployment that made one, and for the person who lets readers go on ([`let_go`]). Whatever
//! stops before it leaves every reader where it was, and the next run moves the mark.

use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
};

use anyhow::Context;
use lakehouse_domain::{
    industrial_complex_lakehouse_contract_by_table_name, released_with, LakehouseTableContract,
    TableName,
};
use lakehouse_infrastructure::{
    iceberg_rest_catalog::{Release, ReleasedEdition, Stands},
    rows_head, same_rows, IcebergRestCatalog, IcebergSnapshotSummary,
};

use crate::partition_states::PartitionStates;

/// What the readers of a set read once its mark was settled: `{"released": {…}}` or `{"behind": {…}}`.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Settled {
    /// The edition that was asked for.
    Released {
        /// The table that carries the mark.
        table: TableName,
        /// The run whose edition it is.
        run: String,
        /// Whether the mark moved there now.
        moved: bool,
        /// Each table's commits whose rows are in it, from the one it names back; none of a table without a row.
        commits: BTreeMap<String, Vec<i64>>,
    },
    /// The one they read before.
    Behind {
        /// The table that carries the mark.
        table: TableName,
        /// What the mark waits for.
        because: String,
    },
}

fn contract_of(table: TableName) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contract_by_table_name(table.as_str())
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// `edition` as the readers of `table`'s set read it, whose tables hold `commits`, newest first.
fn released(
    table: TableName,
    edition: ReleasedEdition,
    moved: bool,
    commits: BTreeMap<String, Vec<i64>>,
) -> Settled {
    let of_it = |(name, commits): (String, Vec<i64>)| {
        let log = edition.tables.get(&name).map(|stands| stands.log);
        let from = commits.into_iter().skip_while(|id| Some(*id) != log);
        (name, from.collect())
    };
    let commits = commits.into_iter().map(of_it).collect();
    Settled::Released {
        table,
        run: edition.run,
        moved,
        commits,
    }
}

fn ids(history: &[IcebergSnapshotSummary]) -> Vec<i64> {
    history.iter().map(|commit| commit.snapshot_id).collect()
}

/// Publishes the candidates of `catalog`'s run, once every blocking check of its tables passed, a commit a table, and
/// [brings](bring_along) their readers to them.
///
/// stdout: one JSON line a table, `{"published": {…}}`, and one a set, [`Settled`].
///
/// # Errors
/// When the catalog refuses a commit, or a current table cannot follow.
pub async fn publish<Followed: Future<Output = anyhow::Result<()>>>(
    catalog: &IcebergRestCatalog,
    follow: impl Fn(&'static LakehouseTableContract) -> Followed,
) -> anyhow::Result<()> {
    for table in catalog.publish_candidates().await? {
        println!("{}", serde_json::json!({ "published": table }));
    }
    bring_along(catalog, follow).await
}

/// Removes the candidates of `catalog`'s run, which a check refused or none judged, and [brings](bring_along) readers to
/// what a run before it published.
///
/// stdout: one JSON line a table, `{"discarded": "<table>"}`, and one a set, [`Settled`].
///
/// # Errors
/// [`publish`]'s.
pub async fn discard<Followed: Future<Output = anyhow::Result<()>>>(
    catalog: &IcebergRestCatalog,
    follow: impl Fn(&'static LakehouseTableContract) -> Followed,
) -> anyhow::Result<()> {
    for table in catalog.discard_candidates().await? {
        println!("{}", serde_json::json!({ "discarded": table }));
    }
    bring_along(catalog, follow).await
}

/// Brings the current table of each table `catalog`'s run writes to its published rows (`follow`), and then the mark of
/// every set of them, and with it that set's readers.
///
/// What a run cut off in between left, its next try or the lane's next run goes on from.
async fn bring_along<Followed: Future<Output = anyhow::Result<()>>>(
    catalog: &IcebergRestCatalog,
    follow: impl Fn(&'static LakehouseTableContract) -> Followed,
) -> anyhow::Result<()> {
    let candidates = catalog.candidate_branches();
    let mut sets = BTreeSet::new();
    for (table, _) in candidates.tables()? {
        sets.extend(released_with(table)?.first().copied());
        let contract = contract_of(table)?;
        if contract.current_table().is_none() {
            continue;
        }
        // A table its first load has not made yet has nothing to follow, nor has one whose rebuild is not published.
        let stored = catalog.load_stored(table).await?;
        if stored.is_some_and(|stored| stored.unpublished.is_none()) {
            follow(contract).await?;
        }
    }
    if let Some(run) = candidates.run() {
        for first in sets {
            println!(
                "{}",
                serde_json::to_string(&settle(catalog, first, run).await?)?
            );
        }
    }
    Ok(())
}

/// Moves the mark of `table`'s set to where its tables stand, as `run` left them.
///
/// It stays where no row moved, while readers are held at an edition they were [taken back](take_back) to, and while a
/// table of the set is on its way: a branch of it is not published
/// ([`lakehouse_infrastructure::iceberg_rest_catalog::Stored`]) or its current table is at other rows than it.
///
/// # Errors
/// When a table cannot be read, or the catalog refuses the mark.
pub async fn settle(
    catalog: &IcebergRestCatalog,
    table: TableName,
    run: &str,
) -> anyhow::Result<Settled> {
    let set = released_with(table)?;
    let table = set.first().copied().unwrap_or(table);
    let behind = |because: String| Ok(Settled::Behind { table, because });
    let mut now = ReleasedEdition {
        run: run.to_owned(),
        tables: BTreeMap::new(),
        part: false,
    };
    let mut commits = BTreeMap::new();
    for name in set {
        let Some(stored) = catalog.load_stored(name).await? else {
            continue;
        };
        if let Some(branch) = stored.unpublished {
            return behind(format!("{name}: {branch} is not published"));
        }
        commits.insert(name.to_string(), ids(&stored.history));
        let Some(log) = rows_head(&stored.history).map(|head| head.snapshot_id) else {
            continue;
        };
        let followed = match contract_of(name)?.current_table() {
            Some(current) => {
                let stored = catalog.as_stored();
                stored.load_followed(current.table_name).await?
            }
            None => None,
        };
        if let Some(followed) =
            followed.filter(|followed| !same_rows(&stored.history, log, followed.log))
        {
            return behind(format!(
                "{name}: its current table holds the rows of {}, not of {log}",
                followed.log
            ));
        }
        now.part |= !PartitionStates::of(&stored.history)?.settled();
        let current = followed.and_then(|followed| followed.current);
        now.tables.insert(name.to_string(), Stands { log, current });
    }
    let (mark, moved) = catalog
        .move_release(table, |was| Ok(Release::after(was, now)))
        .await?;
    let mark = mark.with_context(|| format!("{table} has no release mark after one was set"))?;
    if mark.held {
        let run = mark.edition.run;
        return behind(format!("readers are held at the edition of {run}"));
    }
    Ok(released(table, mark.edition, moved, commits))
}

/// Takes the readers of `table`'s set back to the edition before the one they read, in one commit, and holds them there:
/// no run moves the mark until they are [let go](let_go). It stays when they are held already.
///
/// # Errors
/// When the set has no edition before, a table cannot be read, or the catalog refuses the mark.
pub async fn take_back(catalog: &IcebergRestCatalog, table: TableName) -> anyhow::Result<Settled> {
    let set = released_with(table)?;
    let table = set.first().copied().unwrap_or(table);
    let (mark, moved) = catalog
        .move_release(table, |was| {
            was.map_or_else(|| Err("it has no release mark".to_owned()), Release::back)
        })
        .await?;
    let mark = mark.with_context(|| format!("{table} has no release mark after one was set"))?;
    let mut commits = BTreeMap::new();
    for name in set {
        // As its readers see it from now on.
        if let Some(history) = catalog.load_main_snapshot_history(name).await? {
            commits.insert(name.to_string(), ids(&history));
        }
    }
    Ok(released(table, mark.edition, moved, commits))
}

/// Lets the readers of `table`'s set go on to where its tables stand.
///
/// # Errors
/// [`settle`]'s.
pub async fn let_go(
    catalog: &IcebergRestCatalog,
    table: TableName,
    run: &str,
) -> anyhow::Result<Settled> {
    catalog
        .move_release(table, |was| Ok(was.and_then(Release::on)))
        .await?;
    settle(catalog, table, run).await
}

#[cfg(test)]
mod tests;
