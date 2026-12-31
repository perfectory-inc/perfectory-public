//! `read-source-delivery`: when each source last delivered something new, read from the Bronze ledger, and the objects
//! Bronze holds that the ledger does not name, which no lane reads: a load takes what the ledger lists.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Context as _;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use collection_domain::{
    bronze_content_object_key_checksum, renamed_source_slugs, BRONZE_CONTENT_KEY_SEPARATOR,
};
use foundation_outbox::object_storage::{
    R2InventoryObject, R2InventoryRequest, R2ObjectStorageConfig,
};
use foundation_outbox::R2ObjectStorage;
use foundation_publisher_core::ledger_pool;
use foundation_shared_kernel::settings;
use serde::Serialize;
use sqlx::PgPool;

const BRONZE: &str = "bronze/";
/// A collector stores an object before the row that names it: a younger one's row may still be on its way.
const ROW_WITHIN_HOURS: i64 = 24;
/// How many unnamed keys the summary gives of each source (the counts are whole).
const SAMPLE: usize = 3;

pub(super) async fn run() -> anyhow::Result<()> {
    // Listed before the ledger is read, so an object whose row lands meanwhile is named.
    let listing = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("Bronze is listed with a read pair")?,
    )
    .inventory_audit(R2InventoryRequest::new(Some(BRONZE), Some(1000))?)
    .await
    .context("failed to list Bronze")?;
    let pool = ledger_pool::connect(&settings::required("DATABASE_URL")?)
        .await
        .context("failed to connect to database")?;
    let delivered = deliveries(&pool).await?;
    let days: BTreeMap<&str, i64> = delivered
        .iter()
        .map(|(source, delivery)| (source.as_str(), delivery.days_since))
        .collect();
    let summary = serde_json::json!({
        "days_since_delivery": days,
        "newest": delivered,
        "unledgered": unledgered(
            listing.objects(),
            &ledgered(&pool).await?,
            Utc::now() - Duration::hours(ROW_WITHIN_HOURS),
        )?,
        "ledger": ledger(&pool).await?,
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

const DELIVERIES_SQL: &str = "WITH landed AS (
         SELECT source_catalog_id, (collected_at AT TIME ZONE 'Asia/Seoul')::date AS day, max(collected_at) AS at,
                max(snapshot_date) FILTER (WHERE snapshot_basis IN
                    ('provider_snapshot_date', 'provider_file_period', 'provider_updated_at')) AS as_of
         FROM catalog.bronze_object GROUP BY 1, 2
     ), days AS (
         SELECT DISTINCT day FROM landed
     ), newest AS (
         SELECT source_catalog_id, max(day) AS day, max(at) AS at, max(as_of) AS as_of FROM landed GROUP BY 1
     )
     SELECT source.slug, (SELECT count(*) FROM days WHERE days.day > newest.day), newest.at, newest.as_of
     FROM newest
     JOIN catalog.source_catalog source ON source.id = newest.source_catalog_id";

/// How much the ledger holds, and by source how often a file came back as it had been before another took its place.
async fn ledger(pool: &PgPool) -> anyhow::Result<serde_json::Value> {
    sqlx::query_scalar(LEDGER_SQL)
        .fetch_one(pool)
        .await
        .context("failed to count the ledger")
}

/// An item that only ever answered, and landed no file, is left out: its fingerprint is of the fields we compare.
const LEDGER_SQL: &str = "WITH told AS (
         SELECT source, item, fingerprint, seen_at, state = 'landed' AS landed FROM collect.seen
         UNION
         SELECT source, item, fingerprint, seen_at, true FROM collect.seen_in_bronze
     ), turns AS (
         SELECT source, item, fingerprint, landed, fingerprint IS DISTINCT FROM
                lag(fingerprint) OVER (PARTITION BY source, item ORDER BY seen_at) AS turned
         FROM told
     ), items AS (
         SELECT source, count(*) FILTER (WHERE turned) - count(DISTINCT fingerprint) AS returned
         FROM turns GROUP BY source, item HAVING bool_or(landed)
     ), sources AS (
         SELECT source, sum(returned) AS returned FROM items WHERE returned > 0 GROUP BY source
     )
     SELECT json_build_object(
         'objects', (SELECT count(*) FROM catalog.bronze_object),
         'replaced', (SELECT count(*) FROM catalog.bronze_object_version),
         'landed', (SELECT count(*) FROM collect.seen WHERE state = 'landed'),
         'noted', (SELECT count(*) FROM collect.seen WHERE state = 'noted'),
         'returned', (SELECT coalesce(json_object_agg(source, returned), '{}') FROM sources))";

/// Every object the ledger names, now or before (a replaced row's object stays), with its size.
async fn ledgered(pool: &PgPool) -> anyhow::Result<Vec<(String, i64)>> {
    sqlx::query_as(LEDGERED_SQL)
        .fetch_all(pool)
        .await
        .context("failed to read the ledger's objects")
}

const LEDGERED_SQL: &str = "SELECT object_key, size_bytes FROM catalog.bronze_object
     UNION
     SELECT prior_row ->> 'object_key', (prior_row ->> 'size_bytes')::bigint FROM catalog.bronze_object_version";

/// A source's objects the ledger does not name.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
struct Unledgered {
    objects: usize,
    sample: Vec<String>,
}

/// The listed objects older than `cutoff` that `ledgered` does not name, by source. A copy of a named file under the
/// key it had before is named too: before its source was renamed, or before its key carried its checksum.
fn unledgered(
    listed: &[R2InventoryObject],
    ledgered: &[(String, i64)],
    cutoff: DateTime<Utc>,
) -> anyhow::Result<BTreeMap<String, Unledgered>> {
    let named: HashSet<&str> = ledgered.iter().map(|(key, _)| key.as_str()).collect();
    let mut files: HashMap<(String, i64), Vec<Option<&str>>> = HashMap::new();
    for (key, size) in ledgered {
        files
            .entry((file_of(key), *size))
            .or_default()
            .push(bronze_content_object_key_checksum(key));
    }
    let mut found = BTreeMap::<String, Unledgered>::new();
    for object in listed {
        let checksum = bronze_content_object_key_checksum(&object.key);
        let copy = files
            .get(&(file_of(&object.key), object.size_bytes))
            .is_some_and(|checksums| {
                checksums
                    .iter()
                    .any(|other| checksum.is_none() || other.is_none() || *other == checksum)
            });
        if copy || named.contains(object.key.as_str()) {
            continue;
        }
        let modified = object
            .last_modified
            .as_deref()
            .map(DateTime::parse_from_rfc3339)
            .transpose()
            .with_context(|| format!("R2 gave {} a time that is not RFC 3339", object.key))?;
        if modified.is_some_and(|modified| modified > cutoff) {
            continue;
        }
        let source = found.entry(source_of(&object.key).to_owned()).or_default();
        source.objects += 1;
        if source.sample.len() < SAMPLE {
            source.sample.push(object.key.clone());
        }
    }
    Ok(found)
}

/// The source a Bronze key lies under, or its first folder when it is no source's.
fn source_of(key: &str) -> &str {
    let rest = key.strip_prefix(BRONZE).unwrap_or(key);
    let folder = rest.split_once('/').map_or(rest, |(folder, _)| folder);
    folder.strip_prefix("source=").unwrap_or(folder)
}

/// The key without its checksum, under its source's id of today.
fn file_of(key: &str) -> String {
    let mut file = key.to_owned();
    if let Some(checksum) = bronze_content_object_key_checksum(key) {
        file = file.replacen(&format!("{BRONZE_CONTENT_KEY_SEPARATOR}{checksum}"), "", 1);
    }
    let source = source_of(key);
    match renamed_source_slugs().get(source) {
        Some(today) => file.replacen(source, today, 1),
        None => file,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        deliveries, ledger, ledgered, unledgered, BTreeMap, DateTime, Delivery, NaiveDate,
        R2InventoryObject, Unledgered, Utc,
    };

    #[test]
    fn a_file_the_ledger_never_named_is_counted_under_its_source() -> anyhow::Result<()> {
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
            object("hubgokr__synthetic/C.zip", 10, old),
            object("hubgokr__synthetic/D.zip", 10, "2099-01-03"),
        ];
        let cutoff = DateTime::parse_from_rfc3339("2099-01-02T00:00:00Z")?.with_timezone(&Utc);
        let sample = [3, 4, 5].map(|at: usize| listed[at].key.clone()).to_vec();
        assert_eq!(
            unledgered(&listed, &ledger, cutoff)?,
            BTreeMap::from([(
                "hubgokr__synthetic".to_owned(),
                Unledgered { objects: 3, sample }
            )])
        );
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
                sqlx::raw_sql(
                    "INSERT INTO catalog.source_catalog
                         (id, slug, name, provider, dataset_name, auth_kind, payload_format)
                     SELECT gen_random_uuid(), slug, slug, 'synthetic', slug, 'none', 'json'
                     FROM unnest(ARRAY['synthetic_moving', 'synthetic_silent', 'synthetic_never']) AS slug;
                     INSERT INTO catalog.ingestion_run (id, source_catalog_id, trigger, status)
                     SELECT gen_random_uuid(), id, 'test', 'succeeded' FROM catalog.source_catalog;
                     INSERT INTO catalog.bronze_object
                         (id, source_catalog_id, ingestion_run_id, dedupe_key, object_key, checksum_sha256,
                          content_type, size_bytes, collected_at, source_identity_key, snapshot_date,
                          snapshot_granularity, snapshot_basis)
                     SELECT gen_random_uuid(), source.id, run.id, landed.at::text, 'bronze/source=' || source.slug || '/' || landed.day,
                            repeat('a', 64), 'application/json', 1, landed.at, landed.at::text, landed.day,
                            'day', landed.basis
                     FROM (SELECT slug, day::date AS day, (day || ' 12:00+00')::timestamptz AS at, basis FROM (VALUES
                             ('synthetic_silent', '2099-01-01', 'collected_at_fallback'),
                             ('synthetic_moving', '2099-01-01', 'provider_snapshot_date'),
                             ('synthetic_moving', '2099-01-02', 'provider_updated_at'),
                             ('synthetic_moving', '2099-01-20', 'collected_at_fallback')
                           ) AS given (slug, day, basis)) AS landed
                     JOIN catalog.source_catalog source USING (slug)
                     JOIN catalog.ingestion_run run ON run.source_catalog_id = source.id;",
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
                // The object a replaced row named is still in Bronze.
                sqlx::raw_sql(
                    "UPDATE catalog.bronze_object SET object_key = object_key || '-again'
                     WHERE object_key LIKE '%synthetic_silent%'",
                )
                .execute(&admin)
                .await?;
                let mut silent: Vec<_> = ledgered(&pool)
                    .await?
                    .into_iter()
                    .filter(|(key, _)| key.contains("synthetic_silent"))
                    .collect();
                silent.sort();
                assert_eq!(
                    silent,
                    ["2099-01-01", "2099-01-01-again"]
                        .map(|name| (format!("bronze/source=synthetic_silent/{name}"), 1))
                );
                // One file came back as it had been, one only ever changed, one item is an answer without a file.
                sqlx::raw_sql(
                    "INSERT INTO collect.seen (source, item, fingerprint, state, run_id, seen_at)
                     SELECT 'synthetic_moving', item, fingerprint, state,
                            CASE state WHEN 'landed' THEN gen_random_uuid() END, day::timestamptz
                     FROM (VALUES ('back', 'a', 'landed', '2099-01-01'), ('back', 'b', 'landed', '2099-01-02'),
                                  ('back', 'a', 'noted', '2099-01-03'), ('on', 'a', 'landed', '2099-01-01'),
                                  ('on', 'b', 'landed', '2099-01-02'), ('on', 'c', 'noted', '2099-01-03'),
                                  ('answer', 'a', 'noted', '2099-01-01'), ('answer', 'b', 'noted', '2099-01-02'),
                                  ('answer', 'a', 'noted', '2099-01-03')
                          ) AS told (item, fingerprint, state, day)",
                )
                .execute(&admin)
                .await?;
                assert_eq!(
                    ledger(&pool).await?,
                    serde_json::json!({
                        "objects": 4, "replaced": 1, "landed": 4, "noted": 5,
                        "returned": { "synthetic_moving": 1 }
                    })
                );
                Ok(())
            },
        )
        .await
    }
}
