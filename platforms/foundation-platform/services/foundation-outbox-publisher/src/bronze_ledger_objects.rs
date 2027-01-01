//! The files each source gave, the one place a Silver plan learns what there is to load (`collect.landed`: the index of the
//! records written beside the files, `crates/collect`'s `received`).
//!
//! It holds every file, when the run that received it started (`collected_at`) and when it was written down (`landed_at`).
//! Neither is read from the key: a key names a provider file and its bytes and carries no run stamp, and a copy would reset
//! R2's own modification time. A file that came back after another had taken its place is there once more, and is loaded
//! once more.

use std::collections::BTreeSet;

use anyhow::Context;
use chrono::{DateTime, NaiveDate, Utc};
use foundation_publisher_core::code_change;
use foundation_shared_kernel::settings;
use sqlx::PgPool;

/// One file a source gave, each time it took another's place.
#[derive(Clone, Debug, Eq, PartialEq, sqlx::FromRow)]
pub(crate) struct LedgerObject {
    pub(crate) source_slug: String,
    pub(crate) key: String,
    /// What a table records that loaded it: its key, which a file that came back holds beside the record of that.
    pub(crate) landing: String,
    /// The provider file it is an upload of. Two uploads of one file (a month asked again, a file the provider updated) are
    /// one file; a re-derivation reads only the newest of them. An edition the provider keeps beside the newer ones, and one
    /// of a year, is a file of its own.
    pub(crate) file: String,
    pub(crate) size_bytes: i64,
    /// When the run that received it started: its `source_snapshot_id`.
    pub(crate) collected_at: DateTime<Utc>,
    pub(crate) landed_at: DateTime<Utc>,
    /// The keys it had before, with the same bytes, oldest first: a table that recorded one of them has loaded it.
    pub(crate) former_keys: Vec<String>,
    /// The provider's id of the file, when it has one.
    pub(crate) provider_file_id: Option<String>,
    /// The day the provider says it updated the file.
    pub(crate) provider_updated_at: Option<NaiveDate>,
    /// Whether the provider had replaced the file before it was received: it landed after newer ones.
    pub(crate) earlier_edition: bool,
    /// The year the edition is of, when only the provider's list says it.
    pub(crate) edition_year: Option<String>,
}

impl LedgerObject {
    /// Whether a load whose table records `recorded` still owes this object, known by its landing and the keys it had before
    /// (`code_change::owed`): one it has not recorded, or, while the run rebuilds under `rebuild`, one it has not recorded
    /// under that version.
    pub(crate) fn is_owed(&self, recorded: &BTreeSet<String>, rebuild: Option<&str>) -> bool {
        let names = std::iter::once(&self.landing).chain(&self.former_keys);
        code_change::owed(recorded, names.map(String::as_str), rebuild)
    }
}

/// The files of `slugs`, oldest landing first.
///
/// # Errors
/// The ledger cannot be read.
pub(crate) async fn objects_of(
    pool: &PgPool,
    slugs: &[String],
) -> anyhow::Result<Vec<LedgerObject>> {
    sqlx::query_as(
        "SELECT source AS source_slug, object_key AS key, landing, file, bytes AS size_bytes, collected_at, landed_at,
                ARRAY(SELECT jsonb_array_elements_text(said -> 'former_keys')) AS former_keys,
                said ->> 'provider_file_id' AS provider_file_id,
                (said ->> 'provider_updated_at')::date AS provider_updated_at,
                coalesce((said ->> 'earlier_edition')::boolean, false) AS earlier_edition,
                said ->> 'edition_year' AS edition_year
           FROM collect.landed
          WHERE source = ANY($1)
          ORDER BY landed_at, record, line",
    )
    .bind(slugs)
    .fetch_all(pool)
    .await
    .with_context(|| format!("failed to read the Bronze ledger of {}", slugs.join(", ")))
}

/// The ledger, from `DATABASE_URL` (the scripts build it from the release's recovery env, as every
/// collector does).
///
/// # Errors
/// `DATABASE_URL` is unset or the database refuses the connection.
pub(crate) async fn ledger_from_env() -> anyhow::Result<PgPool> {
    foundation_publisher_core::ledger_pool::connect(&settings::required("DATABASE_URL")?)
        .await
        .context("failed to connect to the Bronze ledger (DATABASE_URL)")
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use foundation_disposable_database::{login, run_in_production_database, TestResult};
    use foundation_publisher_core::{code_change, received_through::newest_records};

    use super::{objects_of, LedgerObject};

    #[test]
    fn an_object_a_table_recorded_under_a_former_key_is_loaded() {
        let at = chrono::DateTime::UNIX_EPOCH;
        let object = LedgerObject {
            source_slug: "courtauctiongokr__item".to_owned(),
            key: "bronze/source=courtauctiongokr__item/item--sha256-00.gz".to_owned(),
            landing: "bronze/source=courtauctiongokr__item/item--sha256-00.gz".to_owned(),
            file: "bronze/source=courtauctiongokr__item/item.gz".to_owned(),
            size_bytes: 1,
            collected_at: at,
            landed_at: at,
            former_keys: vec!["bronze/source=courtauctiongokr__auction_item/a.gz".to_owned()],
            provider_file_id: None,
            provider_updated_at: None,
            earlier_edition: false,
            edition_year: None,
        };
        assert!(!object.is_owed(&BTreeSet::from([object.key.clone()]), None));
        assert!(!object.is_owed(&BTreeSet::from([object.former_keys[0].clone()]), None));
        assert!(object.is_owed(&BTreeSet::from(["bronze/source=x/y.gz".to_owned()]), None));
        // Recorded as itself: owed again only while a re-derivation names a version it lacks.
        let loaded = BTreeSet::from([object.key.clone()]);
        assert!(!object.is_owed(&loaded, None));
        assert!(object.is_owed(&loaded, Some("v2")));
        assert!(!object.is_owed(
            &BTreeSet::from([code_change::recorded_as(&object.key, Some("v2"))]),
            Some("v2")
        ));
    }

    /// What a load is told of the records: a file once, once more when it came back after another had taken its place, and
    /// an edition kept beside the newer ones, or of a year, as a file of its own.
    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn a_load_is_told_every_file_each_time_it_took_a_place() -> TestResult {
        run_in_production_database("ledger_objects", |admin| async move {
            sqlx::raw_sql(
                r#"INSERT INTO collect.received
                       (source, record, line, object_key, sha256, bytes, content_type, said, collected_at, landed_at)
                   SELECT 'synthetic__files', 'r' || day, 1, 'bronze/source=synthetic__files/f--sha256-' || sha256 || '.csv',
                          sha256, day, 'text/csv', said::jsonb, at, at
                     FROM (SELECT day, repeat(bytes, 64) AS sha256, said, '2099-01-01'::timestamptz + day * '1 day'::interval AS at
                             FROM (VALUES
                                 (1, 'a', '{"provider_file_id": "F", "provider_updated_at": "2098-12-31",
                                            "former_keys": ["bronze/source=synthetic__files/f.csv"]}'),
                                 (2, 'b', '{}'),
                                 (3, 'b', '{}'),
                                 (4, 'a', '{}'),
                                 (5, 'c', '{"earlier_edition": true}'),
                                 (6, 'd', '{"edition_year": "2098"}')
                             ) AS told (day, bytes, said)) AS came"#,
            )
            .execute(&admin)
            .await?;
            let pool = login(&admin, "foundation_publisher").await?;
            let objects = objects_of(&pool, &["synthetic__files".to_owned()]).await?;
            let key = |byte: &str| format!("bronze/source=synthetic__files/f--sha256-{}.csv", byte.repeat(64));
            let landings: Vec<_> = objects.iter().map(|object| object.landing.as_str()).collect();
            let back = format!("{}#r4", key("a"));
            assert_eq!(landings, [&key("a"), &key("b"), &back, &key("c"), &key("d")]);
            // A table that recorded the first of them by its former key still owes the same file when it comes back.
            let recorded = BTreeSet::from([objects[0].former_keys[0].clone(), key("a")]);
            let owed = objects.iter().map(|object| object.is_owed(&recorded, None));
            assert_eq!(owed.collect::<Vec<_>>(), [false, true, true, true, true]);
            assert!(objects.iter().all(|object| object.key.ends_with(".csv")));
            let files: Vec<_> = objects.iter().map(|object| object.file.as_str()).collect();
            let shown = "bronze/source=synthetic__files/f.csv";
            assert_eq!(files, [shown, shown, shown, &key("c"), &key("d")]);
            let first = &objects[0];
            assert_eq!(first.provider_file_id.as_deref(), Some("F"));
            assert_eq!(first.provider_updated_at, "2098-12-31".parse().ok());

            // How far a table has read: the newest record of what it holds, however it recorded it.
            let (a, b) = (key("a"), code_change::recorded_as(&key("b"), Some("v2")));
            let other = "bronze/source=synthetic__absent/g.csv";
            let read = |held: [&str; 3]| {
                let (pool, held) = (pool.clone(), held.map(str::to_owned));
                async move {
                    let held = held.each_ref().map(String::as_str);
                    newest_records(&pool, &held).await
                }
            };
            let through = |record: &str| BTreeMap::from([("synthetic__files".to_owned(), record.to_owned())]);
            assert_eq!(read([&a, &b, other]).await?, through("r2"));
            assert_eq!(read([&b, &back, &a]).await?, through("r4"));
            assert_eq!(read([other; 3]).await?, BTreeMap::new());
            Ok(())
        })
        .await
    }
}
