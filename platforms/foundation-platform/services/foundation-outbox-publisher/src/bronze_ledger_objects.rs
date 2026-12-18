//! The Bronze objects of a source as the ledger records them, the one place a Silver plan learns what
//! there is to load (root ADR-0280, amended 2026-11-28 by root ADR-0626 §4).
//!
//! A Bronze write commits its ledger row (`catalog.bronze_object`, root ADR-0016), so the ledger
//! holds every object, when its collector's run collected it (`collected_at`) and when it landed
//! (the row's `created_at`). Neither is read from the key: a key names a provider file and its
//! bytes and carries no run stamp (root ADR-0626 rule 5), and a copy would reset R2's own
//! modification time. A key may change in place while the object's row and bytes stay (the Bronze
//! epoch, root ADR-0626 §8 N2); the version trigger keeps each replaced row
//! (`catalog.bronze_object_version`, ADR-0264), so a plan learns the keys an object had before.
//! A table that recorded one of them has loaded the object.

use std::collections::BTreeSet;

use anyhow::Context;
use chrono::{DateTime, Utc};
use collection_domain::{bronze_content_object_key_checksum, BRONZE_CONTENT_KEY_SEPARATOR};
use foundation_publisher_silver::silver_load_plan::recorded_as;
use foundation_shared_kernel::settings;
use sqlx::{PgPool, Row as _};

/// One Bronze object of the ledger.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LedgerObject {
    pub(crate) source_slug: String,
    pub(crate) key: String,
    pub(crate) size_bytes: i64,
    /// When the collector's run collected it: the object's `source_snapshot_id`.
    pub(crate) collected_at: DateTime<Utc>,
    /// When its row was written, which a re-key keeps.
    pub(crate) landed_at: DateTime<Utc>,
    /// The keys it had before, with the same bytes, oldest first.
    pub(crate) former_keys: Vec<String>,
    /// The provider's id of the file, when the collector recorded one.
    pub(crate) provider_file_id: Option<String>,
    /// The day the provider says it updated the file, when the collector recorded one.
    pub(crate) provider_updated_at: Option<chrono::NaiveDate>,
}

impl LedgerObject {
    /// Whether a table that records `recorded` has loaded this object: under its key, or under a
    /// key it had before with the same bytes, as itself or under a re-derivation's code version
    /// (`{key}@{version}`, `silver_load_plan::recorded_as`).
    pub(crate) fn is_recorded_in(&self, recorded: &BTreeSet<String>) -> bool {
        self.keys().any(|key| {
            recorded.contains(key)
                || recorded
                    .range(format!("{key}@")..)
                    .next()
                    .is_some_and(|found| found.starts_with(&format!("{key}@")))
        })
    }

    /// Whether a table that records `recorded` has loaded this object under the code version
    /// `version` (root ADR-0120, 2026-12-10 addendum).
    pub(crate) fn is_recorded_under(&self, recorded: &BTreeSet<String>, version: &str) -> bool {
        self.keys()
            .any(|key| recorded.contains(&recorded_as(key, Some(version))))
    }

    /// Whether a whole-table load still owes this object: one it has not recorded, or, while the
    /// run re-derives under `derivation`, one it has not recorded under that version.
    pub(crate) fn is_owed(&self, recorded: &BTreeSet<String>, derivation: Option<&str>) -> bool {
        derivation.map_or_else(
            || !self.is_recorded_in(recorded),
            |version| !self.is_recorded_under(recorded, version),
        )
    }

    /// The provider file the object is an upload of: its key less its payload's checksum
    /// (`<stem>.<ext>`). Two uploads of one file (a month asked again, a file the provider
    /// updated) are one file; a re-derivation reads only the newest of them.
    pub(crate) fn file(&self) -> String {
        bronze_content_object_key_checksum(&self.key).map_or_else(
            || self.key.clone(),
            |checksum| {
                self.key
                    .replacen(&format!("{BRONZE_CONTENT_KEY_SEPARATOR}{checksum}"), "", 1)
            },
        )
    }

    fn keys(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.key).chain(&self.former_keys)
    }
}

/// The ledger's objects of `slugs`, oldest landing first.
///
/// # Errors
/// The ledger cannot be read.
pub(crate) async fn objects_of(
    pool: &PgPool,
    slugs: &[String],
) -> anyhow::Result<Vec<LedgerObject>> {
    let rows = sqlx::query(
        "SELECT sc.slug, bo.object_key, bo.size_bytes, bo.collected_at, bo.created_at,                 bo.provider_file_id, bo.provider_updated_at, \
                coalesce(array_agg(v.prior_row ->> 'object_key' ORDER BY v.id) \
                         FILTER (WHERE v.prior_row ->> 'object_key' <> bo.object_key \
                                   AND v.prior_row ->> 'checksum_sha256' = bo.checksum_sha256), \
                         '{}'::text[]) AS former_keys \
         FROM catalog.bronze_object bo \
         JOIN catalog.source_catalog sc ON sc.id = bo.source_catalog_id \
         LEFT JOIN catalog.bronze_object_version v ON v.bronze_object_id = bo.id \
         WHERE sc.slug = ANY($1) \
         GROUP BY bo.id, sc.slug \
         ORDER BY bo.created_at, bo.object_key",
    )
    .bind(slugs)
    .fetch_all(pool)
    .await
    .with_context(|| format!("failed to read the Bronze ledger of {}", slugs.join(", ")))?;
    rows.iter()
        .map(|row| {
            Ok(LedgerObject {
                source_slug: row.try_get("slug")?,
                key: row.try_get("object_key")?,
                size_bytes: row.try_get("size_bytes")?,
                collected_at: row.try_get("collected_at")?,
                landed_at: row.try_get("created_at")?,
                former_keys: row.try_get("former_keys")?,
                provider_file_id: row.try_get("provider_file_id")?,
                provider_updated_at: row.try_get("provider_updated_at")?,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()
        .context("the Bronze ledger answered a row of another shape")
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
    use std::collections::BTreeSet;

    use super::{recorded_as, LedgerObject};

    #[test]
    fn an_object_a_table_recorded_under_a_former_key_is_loaded() {
        let at = chrono::DateTime::UNIX_EPOCH;
        let object = LedgerObject {
            source_slug: "courtauctiongokr__item".to_owned(),
            key: "bronze/source=courtauctiongokr__item/item--sha256-00.gz".to_owned(),
            size_bytes: 1,
            collected_at: at,
            landed_at: at,
            former_keys: vec!["bronze/source=courtauctiongokr__auction_item/a.gz".to_owned()],
            provider_file_id: None,
            provider_updated_at: None,
        };
        assert!(object.is_recorded_in(&BTreeSet::from([object.key.clone()])));
        assert!(object.is_recorded_in(&BTreeSet::from([object.former_keys[0].clone()])));
        assert!(!object.is_recorded_in(&BTreeSet::from(["bronze/source=x/y.gz".to_owned()])));
        // Recorded as itself: owed again only while a re-derivation names a version it lacks.
        let loaded = BTreeSet::from([object.key.clone()]);
        assert!(!object.is_owed(&loaded, None));
        assert!(object.is_owed(&loaded, Some("v2")));
        assert!(!object.is_owed(
            &BTreeSet::from([recorded_as(&object.key, Some("v2"))]),
            Some("v2")
        ));
    }
}
