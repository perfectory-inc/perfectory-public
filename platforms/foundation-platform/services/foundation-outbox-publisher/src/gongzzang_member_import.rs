//! One-off, run again at will before launch (root ADR-0664 §7; one-off: 옛 공짱 회원 이전 완료): the
//! old Gongzzang's member tables, from the copy of its database restored for this run alone
//! (`collect.lanes.gongzzang_member_import.restored_database`, orchestration/foundation_dagster/restored_database.py),
//! whose address the run gives as `<env prefix>_SOURCE_DATABASE_URL`.
//!
//! This first part reads no row. The old service is not this repository's, so its schema is learnt
//! from the copy: the run reports the copy's databases, and each table's columns with their types and
//! the table's estimated rows (the catalog's own count, so no table is scanned on a volume the restore
//! loads lazily). Names and numbers are no person's values, and only they reach the run's log and
//! metadata; the mapping into the member schema (config/gongzzang-member-import.contract.json) reads
//! rows once it names their columns.

use std::collections::BTreeMap;

use anyhow::Context;
use foundation_shared_kernel::settings;
use serde_json::{json, Value};

/// Where the run's restored copy answers.
const SOURCE: &str = "FOUNDATION_PLATFORM_GONGZZANG_MEMBER_IMPORT_SOURCE_DATABASE_URL";

/// Every column of every table outside PostgreSQL's own schemas, in order.
const COLUMNS: &str =
    "SELECT table_schema::text, table_name::text, column_name::text, data_type::text \
     FROM information_schema.columns \
     WHERE table_schema NOT IN ('pg_catalog', 'information_schema') \
     ORDER BY table_schema, table_name, ordinal_position";

/// Each table's estimated rows (`reltuples`, -1 for a table never analysed).
const ESTIMATES: &str = "SELECT n.nspname::text, c.relname::text, c.reltuples::bigint \
     FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
     WHERE c.relkind IN ('r', 'p') AND n.nspname NOT IN ('pg_catalog', 'information_schema')";

/// The report of a copy: its databases and `schema.table` → its columns and estimated rows.
#[must_use]
pub fn report(
    databases: &[String],
    columns: &[(String, String, String, String)],
    estimates: &[(String, String, i64)],
) -> Value {
    let rows: BTreeMap<String, i64> = estimates
        .iter()
        .map(|(schema, table, rows)| (format!("{schema}.{table}"), *rows))
        .collect();
    let mut tables: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for (schema, table, column, kind) in columns {
        tables
            .entry(format!("{schema}.{table}"))
            .or_default()
            .push(json!([column, kind]));
    }
    let tables: serde_json::Map<String, Value> = tables
        .into_iter()
        .map(|(name, columns)| {
            let estimated = rows.get(&name).copied();
            (
                name,
                json!({ "columns": columns, "estimated_rows": estimated }),
            )
        })
        .collect();
    json!({ "databases": databases, "tables": tables })
}

/// `url` naming `database` in place of its own: the restored copy's address is
/// `postgres://user:password@host:port/<database>?<options>`, its user and password percent-encoded.
fn within_database(url: &str, database: &str) -> String {
    let (address, options) = url
        .split_once('?')
        .map_or((url, None), |(a, o)| (a, Some(o)));
    let host = address.rsplit_once('/').map_or(address, |(host, _)| host);
    let name: String = database
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'-' | b'.' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect();
    options.map_or_else(
        || format!("{host}/{name}"),
        |options| format!("{host}/{name}?{options}"),
    )
}

/// Reports the restored copy's schema.
///
/// # Errors
/// The copy's address is not given, it does not connect, or its catalog cannot be read.
pub async fn run() -> anyhow::Result<()> {
    let source = settings::required(SOURCE)?;
    let pool = foundation_publisher_core::ledger_pool::connect(&source)
        .await
        .context("the restored copy of the old Gongzzang database does not connect")?;
    let databases: Vec<String> = sqlx::query_scalar(
        "SELECT datname::text FROM pg_database WHERE NOT datistemplate ORDER BY 1",
    )
    .fetch_all(&pool)
    .await?;
    pool.close().await;
    // A catalog lists one database's tables: each database is read on its own connection, its
    // tables named `database.schema.table`. RDS's own database refuses every connection.
    let (mut columns, mut estimates) = (Vec::new(), Vec::new());
    for database in databases.iter().filter(|name| name.as_str() != "rdsadmin") {
        let pool =
            foundation_publisher_core::ledger_pool::connect(&within_database(&source, database))
                .await
                .with_context(|| {
                    format!("the restored copy's database {database} does not connect")
                })?;
        let within = |schema: String| format!("{database}.{schema}");
        let found: Vec<(String, String, String, String)> =
            sqlx::query_as(COLUMNS).fetch_all(&pool).await?;
        columns.extend(found.into_iter().map(|(s, t, c, k)| (within(s), t, c, k)));
        let found: Vec<(String, String, i64)> = sqlx::query_as(ESTIMATES).fetch_all(&pool).await?;
        estimates.extend(found.into_iter().map(|(s, t, r)| (within(s), t, r)));
        pool.close().await;
    }
    let summary = report(&databases, &columns, &estimates);
    tracing::info!(
        tables = summary["tables"]
            .as_object()
            .map_or(0, serde_json::Map::len),
        "the restored copy's schema"
    );
    foundation_publisher_core::pipes::outcome("unchanged", Some(&summary));
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::report;

    #[test]
    fn a_report_holds_names_types_and_counts_by_table() {
        let column = |table: &str, name: &str, kind: &str| {
            (
                "public".to_owned(),
                table.to_owned(),
                name.to_owned(),
                kind.to_owned(),
            )
        };
        let report = report(
            &["synthetic".to_owned()],
            &[
                column("member", "id", "bigint"),
                column("member", "email", "text"),
                column("office", "id", "bigint"),
            ],
            &[("public".to_owned(), "member".to_owned(), 2)],
        );
        assert_eq!(
            report,
            json!({
                "databases": ["synthetic"],
                "tables": {
                    "public.member": { "columns": [["id", "bigint"], ["email", "text"]], "estimated_rows": 2 },
                    "public.office": { "columns": [["id", "bigint"]], "estimated_rows": null }
                }
            })
        );
    }

    #[test]
    fn a_database_is_named_in_place_of_the_address_s_own() {
        let url = "postgres://user:p%2Fw@db.example.com:5432/postgres?sslmode=require";
        assert_eq!(
            super::within_database(url, "gongzzang_db"),
            "postgres://user:p%2Fw@db.example.com:5432/gongzzang_db?sslmode=require"
        );
        assert_eq!(
            super::within_database("postgres://u:p@h:1/postgres", "a b"),
            "postgres://u:p@h:1/a%20b"
        );
    }
}
