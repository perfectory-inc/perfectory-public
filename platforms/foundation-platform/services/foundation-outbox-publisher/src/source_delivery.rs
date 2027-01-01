//! `read-source-delivery`: when each source last delivered something new, read from the Bronze ledger. What the ledger is
//! made of lies in Bronze beside the files: what it lacks of that is read in first, all of it when the database was lost. A
//! load takes what the ledger lists, so a file that was left without a record is given one here.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Context as _;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use collect::{
    bronze_object_storage::live_write_bronze_object_storage_from_env,
    received::{self, before, Untold},
};
use collection_domain::{
    bronze_content_object_key_checksum, renamed_source_slugs, BRONZE_CONTENT_KEY_SEPARATOR,
};
use foundation_outbox::object_storage::{
    R2InventoryObject, R2InventoryRequest, R2ObjectStorageConfig,
};
use foundation_outbox::R2ObjectStorage;
use foundation_publisher_core::ledger_pool;
use foundation_publisher_silver::hub_provider_release::ProviderMonth;
use foundation_shared_kernel::settings;
use serde::Serialize;
use sqlx::PgPool;

const BRONZE: &str = "bronze/";
/// A collector stores an object before the row that names it: a younger one's row may still be on its way.
const ROW_WITHIN_HOURS: i64 = 24;

pub(super) async fn run() -> anyhow::Result<()> {
    let bronze = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("Bronze is listed with a read pair")?,
    );
    // Listed before the ledger is read, so an object whose row lands meanwhile is named.
    let listing = bronze
        .inventory_audit(R2InventoryRequest::new(Some(BRONZE), Some(1000))?)
        .await
        .context("failed to list Bronze")?;
    let pool = ledger_pool::connect(&settings::required("DATABASE_URL")?)
        .await
        .context("failed to connect to database")?;
    let listed = || listing.objects().iter().map(|object| object.key.as_str());
    let read_in = received::index(&pool, &bronze, listed()).await?;
    let writer = live_write_bronze_object_storage_from_env().await?;
    let before = before::write(&pool, writer.as_ref(), &listed().collect()).await?;
    let cutoff = Utc::now() - Duration::hours(ROW_WITHIN_HOURS);
    let left = untold(listing.objects(), &ledgered(&pool).await?, cutoff)?;
    for (source, files) in &left {
        received::tell(&pool, writer.as_ref(), &bronze, source, files).await?;
    }
    let told: BTreeMap<&str, usize> = left
        .iter()
        .map(|(source, files)| (source.as_str(), files.len()))
        .collect();
    let delivered = deliveries(&pool).await?;
    let days: BTreeMap<&str, i64> = delivered
        .iter()
        .map(|(source, delivery)| (source.as_str(), delivery.days_since))
        .collect();
    let summary = serde_json::json!({
        "days_since_delivery": days,
        "newest": delivered,
        "told": told,
        "ledger": ledger(&pool).await?,
        "read_in": read_in,
        "before": before,
    });
    // The run's log is what prod-check reads.
    println!("read-source-delivery-summary-json {summary}");
    foundation_publisher_core::pipes::outcome("unchanged", Some(&summary));
    Ok(())
}

/// What the Bronze ledger holds of one source.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Delivery {
    /// How many days since its newest object some source delivered one: 0 for one that delivered on the newest day.
    #[serde(skip)]
    days_since: i64,
    newest_at: DateTime<Utc>,
    /// The newest day its provider said the data is of: a day taken from when we asked is not one.
    as_of: Option<NaiveDate>,
}

/// Every source the ledger holds. The command runs after each collector, so its asset judges every source and the
/// console shows these dates (`orchestration/foundation_dagster/source_delivery.py`, `data_status.py`).
async fn deliveries(pool: &PgPool) -> anyhow::Result<BTreeMap<String, Delivery>> {
    let rows: Vec<(String, i64, DateTime<Utc>, Option<NaiveDate>)> = sqlx::query_as(DELIVERIES_SQL)
        .fetch_all(pool)
        .await
        .context("failed to read each source's newest Bronze object")?;
    Ok(rows
        .into_iter()
        .map(|(source, days_since, newest_at, as_of)| {
            let delivery = Delivery {
                days_since,
                newest_at,
                as_of,
            };
            (source, delivery)
        })
        .collect())
}

const DELIVERIES_SQL: &str = "WITH came AS (
         SELECT source, (collected_at AT TIME ZONE 'Asia/Seoul')::date AS on_day, max(collected_at) AS at, max(day) AS as_of
         FROM collect.received WHERE object_key IS NOT NULL GROUP BY 1, 2
     ), days AS (
         SELECT DISTINCT on_day FROM came
     ), newest AS (
         SELECT source, max(on_day) AS on_day, max(at) AS at, max(as_of) AS as_of FROM came GROUP BY 1
     )
     SELECT source, (SELECT count(*) FROM days WHERE days.on_day > newest.on_day), at, as_of FROM newest";

/// How much the ledger holds, and by source how often a file came back as it had been before another took its place.
async fn ledger(pool: &PgPool) -> anyhow::Result<serde_json::Value> {
    sqlx::query_scalar(LEDGER_SQL)
        .fetch_one(pool)
        .await
        .context("failed to count the ledger")
}

const LEDGER_SQL: &str = "SELECT json_build_object(
         'received', (SELECT count(*) FROM collect.received),
         'objects', (SELECT count(DISTINCT object_key) FROM collect.received),
         'returned', (SELECT coalesce(json_object_agg(source, returned), '{}')
                      FROM (SELECT source, count(*) AS returned FROM collect.landed
                            WHERE landing <> object_key GROUP BY source) AS back))";

/// Every object the ledger names, now or before (the object of a key a file had once stays), with its size.
async fn ledgered(pool: &PgPool) -> anyhow::Result<Vec<(String, i64)>> {
    sqlx::query_as(LEDGERED_SQL)
        .fetch_all(pool)
        .await
        .context("failed to read the ledger's objects")
}

const LEDGERED_SQL: &str = "SELECT object_key, bytes FROM collect.received WHERE object_key IS NOT NULL
     UNION
     SELECT jsonb_array_elements_text(said -> 'former_keys'), bytes FROM collect.received WHERE object_key IS NOT NULL
     UNION
     SELECT said ->> 'replaced_key', (said ->> 'replaced_bytes')::bigint FROM collect.received WHERE said ? 'replaced_key'";

/// The listed objects older than `cutoff` that `ledgered` does not name, by the source's id of today. A copy of a named file
/// under the key it had before is named too: before its source was renamed, or before its key carried its checksum.
fn untold(
    listed: &[R2InventoryObject],
    ledgered: &[(String, i64)],
    cutoff: DateTime<Utc>,
) -> anyhow::Result<BTreeMap<String, Vec<Untold>>> {
    let named: HashSet<&str> = ledgered.iter().map(|(key, _)| key.as_str()).collect();
    let mut files: HashMap<(String, i64), Vec<Option<&str>>> = HashMap::new();
    for (key, size) in ledgered {
        files
            .entry((file_of(key)?, *size))
            .or_default()
            .push(bronze_content_object_key_checksum(key));
    }
    let mut found = BTreeMap::<String, Vec<Untold>>::new();
    for object in listed {
        let (key, bytes) = (&object.key, object.size_bytes);
        if named.contains(key.as_str()) || received::record_at(key).is_some() {
            // What a record says is what the ledger holds.
            continue;
        }
        let checksum = bronze_content_object_key_checksum(key);
        let copy = files.get(&(file_of(key)?, bytes)).is_some_and(|checksums| {
            checksums
                .iter()
                .any(|other| checksum.is_none() || other.is_none() || *other == checksum)
        });
        if copy {
            continue;
        }
        let since = object
            .last_modified
            .as_deref()
            .with_context(|| format!("R2 does not say since when it has {key}"))?;
        let since = DateTime::parse_from_rfc3339(since)
            .with_context(|| format!("R2 gave {key} a time that is not RFC 3339"))?
            .with_timezone(&Utc);
        if since <= cutoff {
            let source = source_of(key)?;
            let today = renamed_source_slugs()
                .get(source)
                .map_or(source, |today| today);
            found.entry(today.to_owned()).or_default().push(Untold {
                key: key.clone(),
                bytes,
                since,
                // A lane takes a file of hub.go.kr by the month it is of, and its name says that.
                day: key
                    .rsplit('/')
                    .next()
                    .and_then(|name| ProviderMonth::of_file(name).ok())
                    .map(ProviderMonth::first_day),
            });
        }
    }
    Ok(found)
}

/// The source a Bronze key lies under.
fn source_of(key: &str) -> anyhow::Result<&str> {
    let (source, _) = key
        .strip_prefix(BRONZE)
        .and_then(|rest| rest.strip_prefix("source=")?.split_once('/'))
        .with_context(|| format!("{key} lies under no source"))?;
    Ok(source)
}

/// The key without its checksum, under its source's id of today.
fn file_of(key: &str) -> anyhow::Result<String> {
    let mut file = key.to_owned();
    if let Some(checksum) = bronze_content_object_key_checksum(key) {
        file = file.replacen(&format!("{BRONZE_CONTENT_KEY_SEPARATOR}{checksum}"), "", 1);
    }
    let source = source_of(key)?;
    Ok(match renamed_source_slugs().get(source) {
        Some(today) => file.replacen(source, today, 1),
        None => file,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        deliveries, ledger, ledgered, untold, BTreeMap, DateTime, Delivery, NaiveDate,
        R2InventoryObject, Untold, Utc,
    };

    #[test]
    fn a_file_the_ledger_never_named_is_found_under_its_source() -> anyhow::Result<()> {
        let [one, two] = ["1", "2"].map(|digit| digit.repeat(64));
        let object = |key: &str, size_bytes, day: &str| R2InventoryObject {
            key: format!("bronze/source={key}"),
            size_bytes,
            e_tag: None,
            last_modified: Some(format!("{day}T00:00:00Z")),
        };
        let ledger = [
            (
                format!("bronze/source=hubgokr__synthetic/A--sha256-{one}.zip"),
                10,
            ),
            ("bronze/source=courtauctiongokr__item/B.json".to_owned(), 10),
        ];
        let old = "2099-01-01";
        let listed = [
            object(&format!("hubgokr__synthetic/A--sha256-{one}.zip"), 10, old),
            // Named before its key carried its checksum, and before its source was renamed.
            object("hubgokr__synthetic/A.zip", 10, old),
            object("courtauctiongokr__auction_item/B.json", 10, old),
            // Other bytes under the same provider number, an unnamed file, and one that has just landed.
            object(&format!("hubgokr__synthetic/A--sha256-{two}.zip"), 10, old),
            object("hubgokr__synthetic/A.zip", 11, old),
            object("hubgokr__synthetic/OPN209901010000000001.zip", 10, old),
            object("hubgokr__synthetic/D.zip", 10, "2099-01-03"),
            object("courtauctiongokr__auction_item/E.json", 10, old),
            object(
                "hubgokr__synthetic/received/20990101T000000000000Z-run.json",
                10,
                old,
            ),
        ];
        let cutoff = DateTime::parse_from_rfc3339("2099-01-02T00:00:00Z")?.with_timezone(&Utc);
        let since = DateTime::parse_from_rfc3339("2099-01-01T00:00:00Z")?.with_timezone(&Utc);
        let left = |at: usize| Untold {
            key: listed[at].key.clone(),
            bytes: listed[at].size_bytes,
            since,
            day: if at == 5 {
                NaiveDate::from_ymd_opt(2099, 1, 1)
            } else {
                None
            },
        };
        assert_eq!(
            untold(&listed, &ledger, cutoff)?,
            BTreeMap::from([
                // A file of a source that was renamed is its source's of today.
                ("courtauctiongokr__item".to_owned(), vec![left(7)]),
                (
                    "hubgokr__synthetic".to_owned(),
                    [3, 4, 5].map(left).to_vec()
                ),
            ])
        );
        let nowhere = R2InventoryObject {
            key: "bronze/elsewhere.zip".to_owned(),
            ..listed[5].clone()
        };
        assert!(untold(&[nowhere], &ledger, cutoff).is_err());
        Ok(())
    }

    /// A day on which no source delivered (the platform was paused) ages none of them.
    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn a_source_ages_by_the_days_another_one_delivered(
    ) -> foundation_disposable_database::TestResult {
        foundation_disposable_database::run_in_production_database(
            "days_since_delivery",
            |admin| async move {
                let pool =
                    foundation_disposable_database::login(&admin, "foundation_publisher").await?;
                // One source gave a file, another in its place, and the first again without a day of its own.
                sqlx::raw_sql(
                    r#"INSERT INTO collect.received
                           (source, record, line, object_key, sha256, bytes, content_type, day, said, collected_at, landed_at)
                       SELECT source, 'r' || on_day, 1, 'bronze/source=' || source || '/f--sha256-' || sha256 || '.json',
                              sha256, 1, 'application/json', day::date, said::jsonb, at, at
                         FROM (SELECT *, repeat(byte, 64) AS sha256, (on_day || ' 12:00+00')::timestamptz AS at
                                 FROM (VALUES
                                     ('synthetic_silent', '2099-01-01', 'a', NULL, '{"former_keys": ["bronze/once"]}'),
                                     ('synthetic_moving', '2099-01-01', 'a', '2099-01-01', '{}'),
                                     ('synthetic_moving', '2099-01-02', 'b', '2099-01-02', '{}'),
                                     ('synthetic_moving', '2099-01-20', 'a', NULL, '{}')
                                 ) AS given (source, on_day, byte, day, said)) AS came;
                       INSERT INTO collect.received (source, record, line, item, now, said, collected_at, landed_at)
                       VALUES ('synthetic_silent', 'r2099-01-02', 1, 'f', 'z',
                               '{"replaced_key": "bronze/replaced", "replaced_bytes": 2}', '2099-01-02', '2099-01-02'),
                              ('synthetic_never', 'r2099-01-03', 1, 'answer', 'a', '{}', '2099-01-03', '2099-01-03')"#,
                )
                .execute(&admin)
                .await?;
                let expected = [
                    ("synthetic_moving", 0, 20, NaiveDate::from_ymd_opt(2099, 1, 2)),
                    ("synthetic_silent", 2, 1, None),
                ]
                .map(|(slug, days_since, day, as_of)| {
                    let newest_at = format!("2099-01-{day:02}T12:00:00Z").parse()?;
                    Ok((
                        slug.to_owned(),
                        Delivery {
                            days_since,
                            newest_at,
                            as_of,
                        },
                    ))
                });
                let expected: Result<BTreeMap<_, _>, chrono::ParseError> =
                    expected.into_iter().collect();
                assert_eq!(deliveries(&pool).await?, expected?);
                // The object of a key a file had once is still in Bronze.
                let mut once = ledgered(&pool).await?;
                once.retain(|(key, _)| !key.contains("--sha256-"));
                once.sort();
                let named = [("bronze/once", 1), ("bronze/replaced", 2)];
                assert_eq!(once, named.map(|(key, bytes)| (key.to_owned(), bytes)));
                assert_eq!(
                    ledger(&pool).await?,
                    serde_json::json!({
                        "received": 6, "objects": 3, "returned": { "synthetic_moving": 1 }
                    })
                );
                Ok(())
            },
        )
        .await
    }
}
