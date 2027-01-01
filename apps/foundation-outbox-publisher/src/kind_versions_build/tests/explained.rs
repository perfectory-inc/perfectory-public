//! What explains a change of any size, held to the gate it answers.

use async_trait::async_trait;
use lakehouse_domain::LakehouseError;
use lakehouse_infrastructure::{iceberg_rest_catalog::REBUILD_MARK, TableMetadataSource};

use super::super::*;
use super::opening::catalog;

/// The input's commits, numbered from 1, each on the one before it: what it was, what it names and the objects it took.
const COMMITS: [(&str, &[(&str, &str)], &str); 10] = [
    (
        "append",
        &[(code_change::COMMIT_SUMMARY, "first rule")],
        "a@first rule",
    ),
    ("append", &[], "b"),
    (
        "append",
        &[(code_change::COMMIT_SUMMARY, "second rule")],
        "a@second rule,b@second rule",
    ),
    ("replace", &[], ""),
    ("append", &[], "c"),
    (
        "append",
        &[(code_change::COMMIT_SUMMARY, "second rule")],
        "c@second rule",
    ),
    ("delete", &[(REBUILD_MARK, "built again")], ""),
    (
        "append",
        &[(code_change::COMMIT_SUMMARY, "second rule")],
        "a@second rule,b@second rule,c@second rule",
    ),
    ("append", &[], "d"),
    ("append", &[(CODE_VERSION_PROPERTY, "a Gold's code")], ""),
];

/// The input at its commit `head`, the commits before `oldest` expired and what they took still recorded.
#[derive(Debug)]
struct OneInput {
    oldest: i64,
    head: i64,
}

#[async_trait]
impl TableMetadataSource for OneInput {
    async fn load_table(
        &self,
        _: lakehouse_domain::TableName,
    ) -> Result<Option<Value>, LakehouseError> {
        let mut snapshots = Vec::new();
        let mut properties = BTreeMap::new();
        for (id, (operation, named, objects)) in (1..=self.head).zip(COMMITS) {
            let record = "foundation.ingest-batch-objects";
            properties.insert(format!("{record}.{id}"), objects);
            if id < self.oldest {
                continue;
            }
            let mut summary = json!({"operation": operation, record: objects});
            for (name, value) in named {
                summary[*name] = json!(value);
            }
            let mut snapshot = json!({"snapshot-id": id, "timestamp-ms": id,
                "manifest-list": "s3://fixture/a.avro", "summary": summary});
            if id > 1 {
                snapshot["parent-snapshot-id"] = json!(id - 1);
            }
            snapshots.push(snapshot);
        }
        Ok(Some(json!({
            "metadata-location": "s3://fixture/metadata/00001.json",
            "metadata": {
                "table-uuid": "0190f0a4-7a54-7c3e-9d5e-1f5b9e7f0a12",
                "current-snapshot-id": self.head,
                "refs": {"main": {"snapshot-id": self.head, "type": "branch"}},
                "properties": properties,
                "snapshots": snapshots,
            }
        })))
    }

    async fn authorize(&self, request: &mut reqwest::Request) -> Result<(), LakehouseError> {
        request.headers_mut().insert(
            reqwest::header::AUTHORIZATION,
            reqwest::header::HeaderValue::from_static("Bearer fixture"),
        );
        Ok(())
    }
}

/// Nine tenths of a 시도's documents change: admitted once for each rule that moved, the code's or an input's, and
/// refused when the next build finds the same rule, also once expiry has taken the commits that say so.
#[tokio::test]
async fn a_rule_that_moved_explains_one_build_and_not_the_next() -> anyhow::Result<()> {
    const INPUT: &str = "silver.registered_factory";
    for (oldest, from, to, why) in [
        (1, 1, 2, None),
        (1, 2, 3, Some("second rule")),
        // A compaction, a load of what is new and another load of the rule came after it.
        (1, 2, 6, Some("second rule")),
        (1, 3, 6, None),
        (1, 5, 6, None),
        (1, 6, 8, Some("built again")),
        (1, 8, 9, None),
        (1, 9, 10, Some("a Gold's code")),
        (1, 10, 10, None),
        // The older pin itself expired.
        (3, 2, 3, None),
        // A tag kept it, and the commits before it expired.
        (2, 2, 3, Some("second rule")),
        (5, 5, 6, None),
    ] {
        let catalog = catalog(OneInput { oldest, head: to }, INPUT)?;
        let pins = |snapshot: i64| BTreeMap::from([(INPUT.to_owned(), snapshot)]);
        let (before, now) = (pins(from), pins(to));
        let built_before = std::iter::once(("code", &before));
        let explanations = Explanations::read(&catalog, ("code", &now), built_before).await?;
        let verdict = |built_under: &str| {
            judge(
                "gold.parcel_factory",
                Some("99"),
                (100, 100, 90),
                0.01,
                None,
                || Ok(explanations.since(built_under, &before)),
                || Ok(0),
            )
        };
        let found = verdict("code")?;
        match (&found, why) {
            (Verdict::Admitted(Some(found)), Some(why)) => {
                assert!(found.contains(INPUT) && found.contains(why), "{found}");
            }
            (Verdict::Refused(_), None) => {}
            _ => anyhow::bail!("{from} to {to}, held from {oldest}: {found:?}"),
        }
        assert_eq!(
            verdict("older code")?,
            Verdict::Admitted(Some("the code version moved to code".to_owned())),
            "{from} to {to}"
        );
    }
    Ok(())
}
