//! What each column holds of a person (`config/privacy-columns.contract.json`), against the database the migrations make: a
//! column without a grade, a table that holds a member with no period, and one whose rows a leaving member's erasing never
//! reaches each fail here.

use std::collections::{BTreeMap, BTreeSet};

use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_member_api::erasure::ERASED;
use serde::Deserialize;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Grade {
    None,
    Member,
    Staff,
    Personal,
    Unique,
}

#[derive(Deserialize)]
struct Columns {
    without_period: BTreeMap<String, String>,
    tables: BTreeMap<String, BTreeMap<Grade, Vec<String>>>,
}

#[derive(Deserialize)]
struct Retention {
    kinds: Vec<Kind>,
}

#[derive(Deserialize)]
struct Kind {
    on_leave: String,
    stores: Vec<String>,
}

fn contracts() -> serde_json::Result<(Columns, Retention)> {
    Ok((
        serde_json::from_str(include_str!(
            "../../../config/privacy-columns.contract.json"
        ))?,
        serde_json::from_str(include_str!(
            "../../../config/privacy-retention.contract.json"
        ))?,
    ))
}

#[test]
fn a_table_that_holds_a_member_has_its_period() -> serde_json::Result<()> {
    let (columns, retention) = contracts()?;
    let kept: BTreeSet<&String> = retention
        .kinds
        .iter()
        .flat_map(|kind| &kind.stores)
        .collect();
    let of_a_member = [Grade::Member, Grade::Personal, Grade::Unique];
    let missing: Vec<&String> = columns
        .tables
        .iter()
        .filter(|(table, grades)| {
            of_a_member.iter().any(|grade| grades.contains_key(grade))
                && !kept.contains(table)
                && !columns.without_period.contains_key(*table)
        })
        .map(|(table, _)| table)
        .collect();
    assert!(
        missing.is_empty(),
        "{missing:?} hold a member and are in no kind of privacy-retention.contract.json"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn every_column_says_what_it_holds_of_a_person() -> TestResult {
    run_in_production_database("privacy_columns", |admin| async move {
        let (columns, retention) = contracts()?;
        let made: Vec<(String, String)> = sqlx::query_as(
            "SELECT n.nspname || '.' || c.relname, a.attname::text FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
             WHERE c.relkind IN ('r', 'p') AND n.nspname !~ '^(pg_|information_schema$|public$)'",
        )
        .fetch_all(&admin)
        .await?;
        let made: BTreeSet<(String, String)> = made.into_iter().collect();
        let mut graded = BTreeSet::new();
        for (table, grades) in &columns.tables {
            for column in grades.values().flatten() {
                assert!(
                    graded.insert((table.clone(), column.clone())),
                    "{table}.{column} has two grades"
                );
            }
        }
        let new: Vec<_> = made.difference(&graded).collect();
        let gone: Vec<_> = graded.difference(&made).collect();
        assert!(
            new.is_empty() && gone.is_empty(),
            "config/privacy-columns.contract.json: no grade for {new:?}, and {gone:?} are no more"
        );

        let erased: Vec<String> = ERASED
            .iter()
            .map(|(table, _)| format!("member.{table}"))
            .collect();
        let reached: BTreeSet<String> = sqlx::query_scalar(
            "WITH RECURSIVE gone (id) AS (SELECT t::regclass::oid FROM unnest($1::text[]) t \
             UNION SELECT c.conrelid FROM pg_constraint c JOIN gone ON c.confrelid = gone.id \
             WHERE c.contype = 'f' AND c.confdeltype = 'c') \
             SELECT n.nspname || '.' || c.relname FROM gone JOIN pg_class c ON c.oid = gone.id \
             JOIN pg_namespace n ON n.oid = c.relnamespace",
        )
        .bind(erased)
        .fetch_all(&admin)
        .await?
        .into_iter()
        .collect();
        let left: Vec<&String> = retention
            .kinds
            .iter()
            .filter(|kind| kind.on_leave == "erase")
            .flat_map(|kind| &kind.stores)
            .filter(|store| store.starts_with("member.") && !reached.contains(*store))
            .collect();
        assert!(
            left.is_empty(),
            "{left:?} go with a member who leaves, and no erasure reaches them"
        );
        Ok(())
    })
    .await
}
