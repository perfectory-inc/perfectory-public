//! A table from a lane's engine to the customers' edition, and out of it by the reader the data API has.

use std::sync::Arc;

use anyhow::bail;
use arrow_array::{cast::AsArray as _, types::Float64Type, types::Int64Type, Array};
use foundation_serving_files::datasets::{
    COMPLEX, COMPLEX_DEAL, COMPLEX_EDGE, COMPLEX_REGION, DEAL, DEAL_CELL, DEAL_REGIONS, FACILITY,
    FACTORY_POINTS, FACTORY_REGION, HIGHWAY_ACCESS, OTHER_CODE, REGION, REGION_MOVE, ROAD_ADDRESS,
    STORE,
};
use foundation_serving_files::read::{Files, Keys, Served};
use foundation_serving_files::shape::{file_key, Fact};
use foundation_serving_files::shelf::Shelf;

use super::*;

const CODES: &str = "silver.codes";
const NAMES: &str = "silver.names";
/// Where the codes come from, officially.
const SOURCE: &str = "법정동 코드";

/// What the lanes give of this kind.
const DATASETS: [&str; 16] = [
    COMPLEX,
    COMPLEX_EDGE,
    COMPLEX_DEAL,
    COMPLEX_REGION,
    DEAL,
    DEAL_CELL,
    DEAL_REGIONS,
    FACILITY,
    FACTORY_POINTS,
    FACTORY_REGION,
    HIGHWAY_ACCESS,
    OTHER_CODE,
    REGION,
    REGION_MOVE,
    ROAD_ADDRESS,
    STORE,
];

/// The edition as it is once the one being built comes into service, read as the data API reads it.
pub(crate) struct Coming(Arc<Shelf>);

impl Coming {
    /// Gives it the `tables` of a run that reads what they are of at the snapshot `head`.
    pub(crate) async fn give(
        &self,
        connection: &Connection,
        tables: Vec<Table<'_>>,
        head: i64,
    ) -> anyhow::Result<()> {
        let writer = Writer::new(Arc::clone(&self.0), "0a1b");
        let heads = tables.iter().flat_map(|table| table.of.iter());
        let heads = heads.map(|name| ((*name).to_owned(), head)).collect();
        let behind = Behind::of(&writer, tables, &heads, "1").await?;
        let work = tempfile::tempdir()?;
        behind.spool(connection, work.path())?.put(&writer).await?;
        Ok(())
    }

    async fn open(&self) -> anyhow::Result<(Files<Arc<Shelf>>, Served)> {
        let files = Files::new(Arc::clone(&self.0), &DATASETS, 1 << 20);
        let pointer = files.pointer().await?;
        let edition = pointer.coming().unwrap_or(pointer.edition);
        let served = files.open_edition(edition, &[]).await?;
        Ok((files, served))
    }

    /// Every row of a table as one text of its `columns`, in their order; `-` is none.
    pub(crate) async fn rows(
        &self,
        dataset: &str,
        columns: &[&str],
    ) -> anyhow::Result<Vec<String>> {
        let (files, served) = self.open().await?;
        let read = files.rows(&served, dataset, vec![Keys::All], columns);
        let mut told = Vec::new();
        for rows in read.await? {
            for row in 0..rows.num_rows() {
                let values = columns.iter().map(|name| {
                    let column = rows.column_by_name(name);
                    value(column.with_context(|| format!("no {name}"))?, row)
                });
                told.push(values.collect::<anyhow::Result<Vec<_>>>()?.join(" "));
            }
        }
        Ok(told)
    }

    /// What the edition says of a dataset: where it comes from and of when that is.
    pub(crate) async fn fact(&self, dataset: &str) -> anyhow::Result<Fact> {
        let (_, served) = self.open().await?;
        let fact = served.list(dataset)?.facts().get(dataset);
        Ok(fact
            .with_context(|| format!("no fact of {dataset}"))?
            .clone())
    }

    /// A finished answer.
    pub(crate) async fn answer(&self, dataset: &str, key: &str) -> anyhow::Result<Vec<u8>> {
        let (files, served) = self.open().await?;
        let line = served.file(dataset, key)?;
        let line = line.with_context(|| format!("no {key} of {dataset}"))?;
        Ok(files.whole(&file_key(dataset, &line.name)).await?.to_vec())
    }
}

fn value(column: &dyn Array, row: usize) -> anyhow::Result<String> {
    Ok(if column.is_null(row) {
        "-".to_owned()
    } else if let Some(texts) = column.as_string_opt::<i32>() {
        texts.value(row).to_owned()
    } else if let Some(numbers) = column.as_primitive_opt::<Int64Type>() {
        numbers.value(row).to_string()
    } else if let Some(numbers) = column.as_primitive_opt::<Float64Type>() {
        numbers.value(row).to_string()
    } else if let Some(truths) = column.as_boolean_opt() {
        truths.value(row).to_string()
    } else {
        bail!("no service reads a {}", column.data_type());
    })
}

/// Gives a lane's `tables`, as its run does.
pub(crate) async fn given(
    connection: &Connection,
    tables: Vec<Table<'_>>,
) -> anyhow::Result<Coming> {
    let edition = Coming(Arc::default());
    edition.give(connection, tables, 1).await?;
    Ok(edition)
}

/// A lane of one table, and the bucket.
struct Lane {
    connection: Connection,
    shelf: Arc<Shelf>,
    heads: BTreeMap<String, i64>,
    version: &'static str,
}

impl Lane {
    /// Its table holds `rows`.
    fn new(rows: &str) -> anyhow::Result<Self> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(&format!(
            "CREATE TABLE moves AS SELECT * FROM (VALUES {rows}) AS t(code, now)"
        ))?;
        Ok(Self {
            connection,
            shelf: Arc::default(),
            heads: [(CODES, 1), (NAMES, 1)]
                .map(|(table, head)| (table.to_owned(), head))
                .into(),
            version: "1",
        })
    }

    /// One run: what it says it did and what it put, and nothing when nothing is behind.
    async fn run(&self) -> anyhow::Result<Option<(Value, Vec<String>)>> {
        self.shelf.put_since().await;
        let writer = Writer::new(Arc::clone(&self.shelf), "0a1b");
        let edition = writer.in_service().await?;
        let table = |dataset, says| Table {
            dataset,
            edition: &edition,
            of: vec![CODES],
            from: (dataset == REGION_MOVE)
                .then(|| (SOURCE, "SELECT max(code) FROM moves".to_owned()))
                .into_iter()
                .collect(),
            counts: (dataset == REGION_MOVE)
                .then(|| Count {
                    what: "moves".to_owned(),
                    of: CODES,
                    query: "SELECT count(*) FROM moves".to_owned(),
                })
                .into_iter()
                .collect(),
            says,
        };
        let moves = "SELECT code AS key, now FROM moves ORDER BY key";
        let tables = vec![
            table(REGION_MOVE, Says::Rows(WHOLE, moves.to_owned())),
            table(FACTORY_POINTS, Says::Answers(answer)),
        ];
        let behind = Behind::of(&writer, tables, &self.heads, self.version).await?;
        if behind.is_empty() {
            return Ok(None);
        }
        let has = [REGION_MOVE, FACTORY_POINTS, STORE].map(|dataset| behind.has(&[dataset]));
        assert_eq!(has, [true, true, false]);
        let work = tempfile::tempdir()?;
        let spooled = behind.spool(&self.connection, work.path())?;
        let said = spooled.put(&writer).await?;
        let left = std::fs::read_dir(work.path())?.count();
        assert_eq!(left, 0, "what was told is not left behind");
        Ok(Some((said, self.shelf.put_since().await)))
    }

    /// The table as customers' answers read it.
    async fn read(&self) -> anyhow::Result<Vec<String>> {
        let edition = Coming(Arc::clone(&self.shelf));
        edition.rows(REGION_MOVE, &["key", "now"]).await
    }
}

/// The answer of the lane: how many moves there are.
fn answer(connection: &Connection, folder: &Path) -> anyhow::Result<()> {
    let count = "SELECT count(*)::VARCHAR FROM moves";
    let count: String = connection.query_row(count, [], |row| row.get(0))?;
    Ok(std::fs::write(folder.join("all"), count)?)
}

/// The datasets of the files among what was put.
fn files(put: &[String]) -> Vec<&str> {
    let files = put.iter().filter_map(|key| {
        let (dataset, _) = key.strip_prefix("serving/")?.split_once("/files/")?;
        Some(dataset)
    });
    files.collect()
}

#[tokio::test]
async fn what_a_lane_tells_is_read_as_it_tells_it() -> anyhow::Result<()> {
    let lane = Lane::new("('9999910200', '9999910300'), ('9999910100', NULL)")?;
    let (said, put) = lane.run().await?.context("nothing was behind")?;
    assert_eq!(
        lane.read().await?,
        ["9999910100 -", "9999910200 9999910300"]
    );
    let edition = Coming(Arc::clone(&lane.shelf));
    assert_eq!(edition.answer(FACTORY_POINTS, "all").await?, b"2");
    assert_eq!(files(&put), [REGION_MOVE, FACTORY_POINTS]);
    for (dataset, rows) in [(REGION_MOVE, 2), (FACTORY_POINTS, 1)] {
        let said = &said[dataset];
        assert_eq!((&said["rows"], &said["files"]), (&json!(rows), &json!(1)));
    }
    Ok(())
}

/// A customer is told of it where the answers come from something.
#[tokio::test]
async fn the_edition_says_where_a_table_comes_from_and_of_when() -> anyhow::Result<()> {
    let lane = Lane::new("('9999910200', '9999910300'), ('9999910100', NULL)")?;
    lane.run().await?.context("nothing was behind")?;
    let edition = Coming(Arc::clone(&lane.shelf));
    let fact = edition.fact(REGION_MOVE).await?;
    assert_eq!(fact.section.sources, [SOURCE]);
    let of: Vec<_> = fact.built.values().map(|built| &built.as_of).collect();
    let newest = (SOURCE.to_owned(), "9999910200".to_owned());
    assert_eq!(of, [&BTreeMap::from([newest])]);
    let fact = edition.fact(FACTORY_POINTS).await?;
    assert_eq!(fact.section.sources, Vec::<String>::new());
    assert!(fact.built.values().all(|built| built.as_of.is_empty()));
    Ok(())
}

/// A table is behind when one it is read from moved or other code reads it, and by nothing else.
#[tokio::test]
async fn a_table_is_given_again_once_what_it_is_of_moved() -> anyhow::Result<()> {
    let mut lane = Lane::new("('9999910100', '9999910300')")?;
    lane.run().await?.context("nothing was behind")?;
    assert!(lane.run().await?.is_none(), "nothing moved");
    lane.heads.insert(NAMES.to_owned(), 2);
    assert!(lane.run().await?.is_none(), "it is not read from that one");

    // The rows it was are the file it was: only the list says what they are of now.
    lane.heads.insert(CODES.to_owned(), 2);
    let (_, put) = lane.run().await?.context("its table moved")?;
    assert_eq!(files(&put), Vec::<&str>::new());
    assert!(lane.run().await?.is_none(), "it was given");

    lane.version = "2";
    lane.connection
        .execute_batch("UPDATE moves SET now = '9999910400'")?;
    let (_, put) = lane.run().await?.context("other code reads it")?;
    assert_eq!(files(&put), [REGION_MOVE]);
    assert_eq!(lane.read().await?, ["9999910100 9999910400"]);
    Ok(())
}

/// The counts are of what the edition has, not of what the lane last made: a run that is refused changes nothing of them.
#[tokio::test]
async fn a_table_of_much_less_than_the_last_is_refused_and_the_last_one_stays() -> anyhow::Result<()>
{
    let mut lane = Lane::new("('9999910100', '9999910300'), ('9999910200', '9999910300')")?;
    let (said, _) = lane.run().await?.context("nothing was behind")?;
    let beside = &said[REGION_MOVE]["beside_the_last"]["moves"];
    assert_eq!(
        (&beside["before"], &beside["after"]),
        (&json!(null), &json!(2))
    );
    let last = lane.read().await?;
    lane.connection
        .execute_batch("DELETE FROM moves WHERE code = '9999910100'")?;
    lane.heads.insert(CODES.to_owned(), 2);
    for _ in 0..2 {
        let refused = lane.run().await.err().context("it was given")?;
        let refused = format!("{refused:#}");
        assert!(refused.contains("1 moves, fewer than"), "{refused}");
    }
    assert_eq!(lane.read().await?, last);
    Ok(())
}

/// Its readers would take it for there being none.
#[tokio::test]
async fn a_table_without_a_row_is_refused_and_the_last_one_stays() -> anyhow::Result<()> {
    let mut lane = Lane::new("('9999910100', '9999910300')")?;
    lane.run().await?.context("nothing was behind")?;
    let last = lane.read().await?;
    lane.connection.execute_batch("DELETE FROM moves")?;
    lane.heads.insert(CODES.to_owned(), 2);
    let refused = lane.run().await.err().context("it was given")?.to_string();
    assert!(refused.contains("region-move has no row"), "{refused}");
    assert_eq!(lane.read().await?, last);
    Ok(())
}

#[tokio::test]
async fn a_table_of_one_no_run_pinned_is_refused() -> anyhow::Result<()> {
    let mut lane = Lane::new("('9999910100', '9999910300')")?;
    lane.heads.remove(CODES);
    let refused = lane.run().await.err().context("it was given")?.to_string();
    assert!(refused.contains("silver.codes is not pinned"), "{refused}");
    Ok(())
}
