//! Each rule against the Python rules' recorded answers (`../golden/*.jsonl`, SSOT 25).

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Context};
use serde_json::Value;

use super::{
    fold_steward_decisions, pair_changes, plan_derivation, projection_document, review_handoff,
    sigungu_crosswalk, Crosswalk, DecidedPair, Evidence, JibunEvidence, OfficialLink,
    PairingInputs, PlanInputs, PlanReview, StewardDecision, TableRow,
};
use crate::legal_dong_code_change_stage::ChangeRow;
use crate::{
    code_go_kr_legal_dong_contract::CONTRACT_JSON,
    legal_dong_code_change_stage::read_pairs_in_force,
};

/// The recorded cases of one function, one JSON object per line.
fn cases(jsonl: &str) -> anyhow::Result<Vec<Value>> {
    jsonl
        .lines()
        .map(|line| serde_json::from_str(line).context("a golden case is not JSON"))
        .collect()
}

/// The recorder's typed forms as plain JSON: a tuple and a set are arrays (a set already sorted), a
/// PNU kept as its code and lot is the one string.
fn plain(value: &Value) -> Value {
    match value {
        Value::Object(map) if map.len() == 1 && map.contains_key("$datetime") => {
            let text = map["$datetime"].as_str().unwrap_or_default();
            chrono::DateTime::parse_from_rfc3339(text).map_or_else(
                |_| Value::String(text.to_owned()),
                |time| {
                    serde_json::to_value(time.with_timezone(&chrono::Utc)).unwrap_or(Value::Null)
                },
            )
        }
        Value::Object(map) if map.len() == 1 && map.contains_key("$pnu") => Value::String(
            map["$pnu"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect(),
        ),
        Value::Object(map) => match (map.get("$tuple").or_else(|| map.get("$set")), map.len()) {
            (Some(items), 1) => plain(items),
            _ => Value::Object(
                map.iter()
                    .map(|(key, item)| (key.clone(), plain(item)))
                    .collect(),
            ),
        },
        Value::Array(items) => Value::Array(items.iter().map(plain).collect()),
        other => other.clone(),
    }
}

/// The positional arguments of a case.
fn args(case: &Value) -> anyhow::Result<Vec<Value>> {
    match plain(&case["args"]) {
        Value::Array(items) => Ok(items),
        other => bail!("case {} has no argument list: {other}", case["case"]),
    }
}

/// A cell as the change table's text column holds it: absent and null are NULL.
fn text(row: &Value, name: &str) -> Option<String> {
    match row.get(name) {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(value.clone()),
        Some(other) => Some(other.to_string()),
    }
}

/// The change table rows of a case, as `code_changes` in a fresh connection.
fn change_table(rows: &Value) -> anyhow::Result<duckdb::Connection> {
    let connection = duckdb::Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, \
         level VARCHAR, effective_date VARCHAR, source VARCHAR)",
    )?;
    let mut insert = connection.prepare("INSERT INTO code_changes VALUES (?, ?, ?, ?, ?, ?)")?;
    for row in rows.as_array().context("the change rows are not a list")? {
        insert.execute(duckdb::params![
            text(row, "kind"),
            text(row, "old_code"),
            text(row, "new_code"),
            text(row, "level"),
            text(row, "effective_date"),
            text(row, "source"),
        ])?;
    }
    drop(insert);
    Ok(connection)
}

#[test]
fn the_sigungu_crosswalk_answers_what_the_python_rules_answered() -> anyhow::Result<()> {
    let cases = cases(include_str!("golden/sigungu_crosswalk_view.jsonl"))?;
    assert!(!cases.is_empty());
    for case in &cases {
        let [rows, cadastral] = &args(case)?[..] else {
            bail!("case {} does not take (rows, cadastral)", case["case"]);
        };
        let connection = change_table(rows)?;
        let pairs = read_pairs_in_force(&connection, "code_changes", "true")?;
        let cadastral: BTreeSet<&str> = cadastral
            .as_array()
            .context("the cadastral 시도 are not a list")?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let (crosswalk, review) = sigungu_crosswalk(&pairs, &cadastral);
        assert_eq!(
            serde_json::json!([crosswalk, review]),
            plain(&case["output"]),
            "case {} ({})",
            case["case"],
            case["test"]
        );
    }
    Ok(())
}

/// An argument given by position or by name; `Value::Null` when neither.
fn argument(case: &Value, position: usize, name: &str) -> anyhow::Result<Value> {
    let positional = args(case)?;
    Ok(positional
        .get(position)
        .cloned()
        .or_else(|| case["kwargs"].get(name).map(plain))
        .unwrap_or(Value::Null))
}

/// The 지번 evidence as the recorder names its type.
fn evidence(value: &Value) -> anyhow::Result<Evidence> {
    Ok(match value.get("$type").and_then(Value::as_str) {
        None if value.is_null() => Evidence::Off,
        Some("JibunEvidence") => Evidence::Jibun(serde_json::from_value(value.clone())?),
        Some("EditionEvidence") => Evidence::Editions {
            by_code: serde_json::from_value::<BTreeMap<String, JibunEvidence>>(
                value["by_code"].clone(),
            )?,
            awaiting: serde_json::from_value(value["awaiting"].clone())?,
        },
        other => bail!("no evidence of type {other:?}"),
    })
}

#[test]
fn the_pairing_answers_what_the_python_rules_answered() -> anyhow::Result<()> {
    let contract: Value = serde_json::from_str(CONTRACT_JSON)?;
    let pairing = &contract["pairing"];
    let cases = cases(include_str!("golden/pair_changes.jsonl"))?;
    assert!(!cases.is_empty());
    let mut wrong = Vec::new();
    for case in &cases {
        let rows: Vec<TableRow> = serde_json::from_value(argument(case, 0, "rows")?)?;
        let decided: Vec<DecidedPair> = match argument(case, 1, "decided")? {
            Value::Null => Vec::new(),
            decided => serde_json::from_value(decided)?,
        };
        let jibun = evidence(&argument(case, 2, "jibun")?)?;
        let official_links: Option<Vec<OfficialLink>> =
            serde_json::from_value(argument(case, 3, "official_links")?)?;
        let min_share = argument(case, 4, "min_share")?
            .as_f64()
            .or_else(|| pairing["jibun_overlap_min_share"].as_f64())
            .context("no min_share")?;
        let land_tolerance: (f64, f64) = match argument(case, 5, "land_tolerance")? {
            Value::Null => (
                pairing["land_match"]["area_relative_tolerance"]
                    .as_f64()
                    .context("no tolerance")?,
                pairing["land_match"]["area_absolute_tolerance_m2"]
                    .as_f64()
                    .context("no tolerance")?,
            ),
            given => serde_json::from_value(given)?,
        };
        let inputs = PairingInputs {
            decided: &decided,
            jibun: &jibun,
            official_links: official_links.as_deref(),
            min_share,
            land_tolerance,
        };
        let mut expected = plain(&case["output"]);
        if let Some(fields) = expected.as_object_mut() {
            fields.remove("$type");
        }
        let got = serde_json::to_value(pair_changes(&rows, inputs)?)?;
        if got != expected {
            let fields: Vec<&String> = expected
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(key, value)| got.get(key.as_str()) != Some(value))
                .map(|(key, _)| key)
                .collect();
            wrong.push(format!(
                "{} ({}): {fields:?}\n  got      {}\n  expected {}",
                case["case"],
                case["test"],
                fields
                    .first()
                    .map_or(Value::Null, |key| got[key.as_str()].clone()),
                fields
                    .first()
                    .map_or(Value::Null, |key| expected[key.as_str()].clone()),
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {} cases differ:\n{}",
        wrong.len(),
        cases.len(),
        wrong.join("\n")
    );
    Ok(())
}

/// The fields of `got` and `expected` that differ, with the first one's two values.
fn difference(case: &Value, got: &Value, expected: &Value) -> Option<String> {
    if got == expected {
        return None;
    }
    let fields: Vec<&String> = expected
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, value)| got.get(key.as_str()) != Some(value))
        .map(|(key, _)| key)
        .collect();
    Some(format!(
        "{} ({}): {fields:?}\n  got      {}\n  expected {}",
        case["case"],
        case["test"],
        fields
            .first()
            .map_or(Value::Null, |key| got[key.as_str()].clone()),
        fields
            .first()
            .map_or(Value::Null, |key| expected[key.as_str()].clone()),
    ))
}

#[test]
fn the_plan_answers_what_the_python_rules_answered() -> anyhow::Result<()> {
    let source_contract: Value = serde_json::from_str(CONTRACT_JSON)?;
    let cases = cases(include_str!("golden/plan_derivation.jsonl"))?;
    assert!(!cases.is_empty());
    let mut wrong = Vec::new();
    for case in &cases {
        let rows: Vec<TableRow> = serde_json::from_value(argument(case, 0, "rows")?)?;
        let recorded: Vec<ChangeRow> = serde_json::from_value(argument(case, 1, "recorded")?)?;
        let contract = match argument(case, 2, "contract")? {
            given if given.get("$contract").is_some() => source_contract.clone(),
            given => given,
        };
        let pairing = &contract["pairing"];
        let cadastral: Vec<String> = serde_json::from_value(argument(case, 3, "cadastral")?)?;
        let cadastral: BTreeSet<&str> = cadastral.iter().map(String::as_str).collect();
        let run_id: String = serde_json::from_value(argument(case, 4, "derivation_run_id")?)?;
        let now = serde_json::from_value(argument(case, 5, "now")?)?;
        let jibun = evidence(&argument(case, 6, "jibun")?)?;
        let official_links: Option<Vec<OfficialLink>> =
            serde_json::from_value(argument(case, 7, "official_links")?)?;
        let inputs = PlanInputs {
            rows: &rows,
            recorded: &recorded,
            min_share: pairing["jibun_overlap_min_share"]
                .as_f64()
                .context("no min_share")?,
            land_tolerance: (
                pairing["land_match"]["area_relative_tolerance"]
                    .as_f64()
                    .context("no tolerance")?,
                pairing["land_match"]["area_absolute_tolerance_m2"]
                    .as_f64()
                    .context("no tolerance")?,
            ),
            cadastral: &cadastral,
            derivation_run_id: &run_id,
            now,
            jibun: &jibun,
            official_links: official_links.as_deref(),
        };
        let connection = duckdb::Connection::open_in_memory()?;
        let got = serde_json::to_value(plan_derivation(&connection, &inputs)?)?;
        wrong.extend(difference(case, &got, &plain(&case["output"])));
    }
    assert!(
        wrong.is_empty(),
        "{} of {} cases differ:\n{}",
        wrong.len(),
        cases.len(),
        wrong.join("\n")
    );
    Ok(())
}

/// A time the Python wrote with `isoformat()`, as the Rust side writes it.
fn utc(value: &Value) -> Value {
    value
        .as_str()
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        .and_then(|time| serde_json::to_value(time.with_timezone(&chrono::Utc)).ok())
        .unwrap_or_else(|| value.clone())
}

#[test]
fn the_steward_fold_answers_what_the_python_rules_answered() -> anyhow::Result<()> {
    let cases = cases(include_str!("golden/fold_steward_decisions.jsonl"))?;
    assert!(!cases.is_empty());
    let mut wrong = Vec::new();
    for case in &cases {
        let decisions: Vec<(String, StewardDecision)> =
            serde_json::from_value(argument(case, 0, "decisions")?)?;
        let review: Vec<PlanReview> = serde_json::from_value(argument(case, 1, "review")?)?;
        let table_codes: BTreeSet<String> =
            serde_json::from_value(argument(case, 2, "table_codes")?)?;
        let now = serde_json::from_value(argument(case, 3, "now")?)?;
        let got = serde_json::to_value(fold_steward_decisions(
            &decisions,
            &review,
            &table_codes,
            now,
        ))?;
        let expected = plain(&case["output"]);
        if got != expected {
            wrong.push(format!(
                "{} ({}):\n  got      {got}\n  expected {expected}",
                case["case"], case["test"]
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {} cases differ:\n{}",
        wrong.len(),
        cases.len(),
        wrong.join("\n")
    );
    Ok(())
}

#[test]
fn the_review_handoff_answers_what_the_python_rules_answered() -> anyhow::Result<()> {
    let cases = cases(include_str!("golden/review_handoff.jsonl"))?;
    assert!(!cases.is_empty());
    let mut wrong = Vec::new();
    for case in &cases {
        // The handoff reads `pair` items only; a test's other kinds carry just the fields it names.
        let review = match argument(case, 0, "review")? {
            Value::Array(items) => items
                .into_iter()
                .filter(|item| item["kind"] == "pair")
                .map(serde_json::from_value)
                .collect::<Result<Vec<PlanReview>, _>>()?,
            other => bail!("review is not a list: {other}"),
        };
        let rows: Vec<TableRow> = serde_json::from_value(argument(case, 1, "rows")?)?;
        let official_read = argument(case, 2, "official_read")?
            .as_bool()
            .context("official_read")?;
        let partial: BTreeMap<String, usize> =
            serde_json::from_value(argument(case, 3, "official_partial_moves")?)?;
        let now = serde_json::from_value(argument(case, 4, "now")?)?;
        let got = serde_json::to_value(review_handoff(
            &review,
            &rows,
            official_read,
            &partial,
            now,
        )?)?;
        let mut expected = plain(&case["output"]);
        expected["published_at_utc"] = utc(&expected["published_at_utc"]);
        wrong.extend(difference(case, &got, &expected));
    }
    assert!(
        wrong.is_empty(),
        "{} of {} cases differ:\n{}",
        wrong.len(),
        cases.len(),
        wrong.join("\n")
    );
    Ok(())
}

#[test]
fn the_projection_answers_what_the_python_rules_answered() -> anyhow::Result<()> {
    let cases = cases(include_str!("golden/projection_document.jsonl"))?;
    assert!(!cases.is_empty());
    let mut wrong = Vec::new();
    for case in &cases {
        let plan = argument(case, 0, "plan")?;
        let crosswalk: Crosswalk = serde_json::from_value(plan["crosswalk"].clone())?;
        let text = |position: usize, name: &str| -> anyhow::Result<String> {
            Ok(serde_json::from_value(argument(case, position, name)?)?)
        };
        let now = serde_json::from_value(argument(case, 4, "now")?)?;
        let got = serde_json::to_value(projection_document(
            &crosswalk,
            &text(1, "snapshot_date")?,
            &text(2, "snapshot_record")?,
            &text(3, "change_snapshot_id")?,
            now,
        ))?;
        let mut expected = plain(&case["output"]);
        expected["built_at_utc"] = utc(&expected["built_at_utc"]);
        wrong.extend(difference(case, &got, &expected));
    }
    assert!(
        wrong.is_empty(),
        "{} of {} cases differ:\n{}",
        wrong.len(),
        cases.len(),
        wrong.join("\n")
    );
    Ok(())
}
