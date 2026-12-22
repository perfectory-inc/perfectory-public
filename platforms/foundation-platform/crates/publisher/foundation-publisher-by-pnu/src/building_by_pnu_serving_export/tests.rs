//! What the bake selects from the Gold rows it scanned.

use serde_json::json;

use super::*;

const PNU_A: &str = "9999900000100000000";
const PNU_B: &str = "9999900000200000000";

fn row(pnu: &str) -> JsonMap<String, JsonValue> {
    JsonMap::from_iter([("pnu".to_owned(), json!(pnu))])
}

fn select<'a>(
    rows: &'a [JsonMap<String, JsonValue>],
    allowlist: Option<&BTreeSet<String>>,
) -> anyhow::Result<Vec<&'a JsonMap<String, JsonValue>>> {
    select_rows_by(rows, allowlist, None, |row| {
        row["pnu"]
            .as_str()
            .map(str::to_owned)
            .context("a row without a PNU")
    })
}

#[test]
fn select_rows_refuses_duplicates_and_scopes_to_the_allowlist() -> anyhow::Result<()> {
    let rows = vec![row(PNU_A), row(PNU_B)];
    assert_eq!(select(&rows, None)?.len(), 2);

    let allowlist = BTreeSet::from([PNU_A.to_owned()]);
    let scoped = select(&rows, Some(&allowlist))?;
    assert_eq!(scoped, vec![&rows[0]]);

    let duplicated = vec![row(PNU_A), row(PNU_A)];
    let error = select(&duplicated, None)
        .err()
        .context("a duplicate PNU must refuse")?;
    assert!(error.to_string().contains(PNU_A), "{error}");

    let absent = BTreeSet::from(["9999900000800000000".to_owned()]);
    let error = select(&rows, Some(&absent))
        .err()
        .context("allowlisting an absent building must refuse")?;
    assert!(error.to_string().contains("9999900000800000000"), "{error}");
    Ok(())
}
