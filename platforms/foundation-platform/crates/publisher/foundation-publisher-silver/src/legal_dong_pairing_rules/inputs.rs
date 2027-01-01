//! What a pairing run reads besides the parcels (`legal_dong_code_change_pairs.py`
//! `exported_snapshot`, `_read_link_file`, `db_decisions`, `pairing_run_id`, SSOT 25).

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use serde_json::Value;

use super::{OfficialLink, StewardDecision, TableRow};

/// The schema of the steward database's export of its standing approvals.
pub const DECISION_EXPORT_SCHEMA: &str = "foundation-platform.legal_dong_steward_decisions.v1";

/// The full table's rows of one snapshot (`snapshot.json`), blanks for nulls.
///
/// # Errors
/// The file is not a list of rows, or it holds none.
pub fn snapshot_rows(snapshot: &Value) -> anyhow::Result<Vec<TableRow>> {
    let rows = snapshot
        .as_array()
        .context("snapshot.json is not a list of rows")?
        .iter()
        .map(|row| {
            let text = |name: &str| row[name].as_str().unwrap_or_default().to_owned();
            TableRow {
                region_cd: text("region_cd"),
                status: text("status"),
                created_date: text("created_date"),
                abolished_date: text("abolished_date"),
                full_name: text("full_name"),
                parent_cd: text("parent_cd"),
            }
        })
        .collect::<Vec<_>>();
    ensure!(
        !rows.is_empty(),
        "snapshot.json holds no rows of the full table"
    );
    Ok(rows)
}

/// `official-links.txt`: one `OLD_PNU NEW_PNU YYYYMMDD` link (the 토지이동일자) per line.
///
/// # Errors
/// A line is not two 19-digit PNUs and the date.
pub fn official_links(text: &str) -> anyhow::Result<Vec<OfficialLink>> {
    let digits = |part: &str, length: usize| {
        part.len() == length && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| match line.split_whitespace().collect::<Vec<_>>()[..] {
            [old, new, day] if digits(old, 19) && digits(new, 19) && digits(day, 8) => {
                Ok((old.to_owned(), new.to_owned(), day.to_owned()))
            }
            _ => bail!(
                "official-links.txt:{}: expected 'OLD_PNU NEW_PNU YYYYMMDD', two 19-digit PNUs and the date",
                index + 1
            ),
        })
        .collect()
}

/// The steward database's standing approvals as the decisions the fold judges: one per decision,
/// named `db:<decision id>`, its steward the decider and its reason the decision's note.
///
/// # Errors
/// The export is another schema, or not whole.
pub fn db_decisions(export: &Value) -> anyhow::Result<Vec<(String, StewardDecision)>> {
    let schema = &export["schema_version"];
    ensure!(
        schema.as_str() == Some(DECISION_EXPORT_SCHEMA),
        "steward decision export is {schema}, not {DECISION_EXPORT_SCHEMA}"
    );
    let decisions = export["decisions"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    ensure!(
        export["decision_count"].as_u64() == Some(decisions.len() as u64),
        "steward decision export is not whole: decision_count does not match its decisions"
    );
    decisions
        .iter()
        .map(|decision| {
            let field = |name: &str| {
                decision[name]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| decision[name].as_i64().map(|number| number.to_string()))
                    .with_context(|| format!("a steward decision has no {name}"))
            };
            Ok((
                format!("db:{}", field("decision_id")?),
                StewardDecision {
                    steward: field("decided_by")?,
                    reason: decision["note"].as_str().unwrap_or_default().to_owned(),
                    approve: vec![format!("{}={}", field("old_code")?, field("new_code")?)],
                    evidence_etag: Some(field("evidence_etag")?),
                },
            ))
        })
        .collect()
}

/// This run's `derivation_run_id`: the table it paired and the second it ran, new on every run
/// (the change table's load unit).
#[must_use]
pub fn pairing_run_id(table_source_record_id: &str, now: DateTime<Utc>) -> String {
    format!(
        "code-go-kr-pairing:{table_source_record_id}:{}",
        now.format("%Y%m%dT%H%M%SZ")
    )
}
