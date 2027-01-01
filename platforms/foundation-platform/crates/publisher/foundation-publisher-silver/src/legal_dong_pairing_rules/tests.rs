//! Each rule against the Python rules' recorded answers (`../golden/*.jsonl`, SSOT 25).

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Context};
use serde_json::Value;

use super::{
    fold_steward_decisions, pair_changes, plan_derivation, projection_document, review_handoff,
    sigungu_crosswalk, Crosswalk, DecidedPair, Evidence, JibunEvidence, OfficialLink,
    PairingInputs, PlanInputs, PlanReview, StewardDecision, TableRow,
};
use crate::legal_dong_code_change_stage::read_pairs_in_force;
use crate::legal_dong_code_change_stage::ChangeRow;
use foundation_publisher_core::legal_dong_table::CONTRACT_JSON;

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
            )?
            .into_iter()
            .map(|(code, evidence)| (code, std::sync::Arc::new(evidence)))
            .collect(),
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

/// Two renames months apart: 갑동 → 새갑동 in 97 in spring, 병동 → 새병동 in 98 in autumn; the
/// names differ, so only 지번 settles them (`test_parcel_edition_pairs.two_changes`).
fn two_changes() -> Vec<TableRow> {
    let row = |code: &str, status: &str, created: &str, abolished: &str| TableRow {
        region_cd: code.to_owned(),
        status: status.to_owned(),
        created_date: created.to_owned(),
        abolished_date: abolished.to_owned(),
        full_name: format!("합성 {code}"),
        parent_cd: String::new(),
    };
    vec![
        row("9700000000", "존재", "20000101", ""),
        row("9711000000", "존재", "20000101", ""),
        row("9711010100", "폐지", "", "20990301"),
        row("9711010300", "존재", "20990301", ""),
        row("9800000000", "존재", "20000101", ""),
        row("9811000000", "존재", "20000101", ""),
        row("9811010100", "폐지", "", "20990901"),
        row("9811010300", "존재", "20990901", ""),
    ]
}

/// A 면 raised to a 읍 takes its 리 along and a 리 made a 동 is that 동, each the one of its name made there that day.
#[test]
fn a_raised_name_is_paired_where_one_code_takes_it() -> anyhow::Result<()> {
    let row = |code: &str, name: &str, created: &str, abolished: &str| TableRow {
        region_cd: code.to_owned(),
        status: if abolished.is_empty() {
            "존재"
        } else {
            "폐지"
        }
        .to_owned(),
        created_date: created.to_owned(),
        abolished_date: abolished.to_owned(),
        full_name: format!("가상도 가상군 {name}"),
        parent_cd: String::new(),
    };
    let rows = [
        row("9912000000", "", "20000101", ""),
        row("9912033000", "무면", "", "20030501"),
        row("9912033021", "무면 물리", "", "20030501"),
        row("9912025900", "무읍", "20030501", ""),
        row("9912025921", "무읍 물리", "20030501", ""),
        row("9912034021", "기면 불리", "", "20150102"),
        row("9912010100", "불동", "20150102", ""),
        // Another 시군구's, another day's, two of the name, one that ended that day, and a 면 made a 동.
        row("9912034022", "기면 흙리", "", "20150102"),
        row("9913010100", "흙동", "20150102", ""),
        row("9912034023", "기면 숲리", "", "20150102"),
        row("9912010200", "숲동", "20150103", ""),
        row("9912034024", "기면 돌리", "", "20150102"),
        row("9912010300", "돌동", "20150102", ""),
        row("9912010400", "돌동", "20150102", ""),
        row("9912035000", "경면", "", "19880423"),
        row("9912026000", "경읍", "19880423", "19880423"),
        row("9912036000", "신면", "", "20150102"),
        row("9912010500", "신동", "20150102", ""),
    ];
    let paired = pair_changes(
        &rows,
        PairingInputs {
            decided: &[],
            jibun: &Evidence::Off,
            official_links: None,
            min_share: 0.9,
            land_tolerance: (0.0, 0.0),
        },
    )?;
    let pairs: BTreeMap<&str, &str> = paired
        .pairs
        .iter()
        .map(|pair| (pair.old_code.as_str(), pair.new_code.as_str()))
        .collect();
    assert_eq!(
        pairs,
        BTreeMap::from([
            ("9912033000", "9912025900"),
            ("9912033021", "9912025921"),
            ("9912034021", "9912010100"),
        ])
    );
    Ok(())
}

/// The editions a test's contract holds, each extracted on the tenth of its month.
fn edition_contract(names: &[&str]) -> Value {
    let editions: serde_json::Map<String, Value> = names
        .iter()
        .map(|name| {
            let day = format!("{}-{}-10", &name[..4], &name[4..]);
            (
                (*name).to_owned(),
                serde_json::json!({"extracted_on": {"earliest": day, "latest": day}}),
            )
        })
        .collect();
    serde_json::json!({"snapshot_id_prefix": "vworldkr__parcel-", "editions": editions})
}

/// Where each edition saw the parcels: 갑동's lots 1–20 move in spring, 병동's 101–120 in autumn.
fn edition_parcels(name: &str) -> Vec<super::Parcel> {
    fn lots(code: &str, from: u32) -> impl Iterator<Item = super::Parcel> + '_ {
        (from..from + 20).map(move |main| (format!("{code}1{main:04}0000"), "대".to_owned(), 100.0))
    }
    let (gap, byeong) = match name {
        "209902" => ("9711010100", "9811010100"),
        "209906" => ("9711010300", "9811010100"),
        _ => ("9711010300", "9811010300"),
    };
    lots(gap, 1).chain(lots(byeong, 101)).collect()
}

/// A parcel table holding the `loaded` editions: the lots of `name` it is asked for, `None` when
/// it lacks the edition.
fn table_holding(
    loaded: &[&str],
    name: &str,
    codes: &BTreeSet<String>,
    lots: Option<&BTreeSet<String>>,
) -> Option<Vec<super::Parcel>> {
    loaded.contains(&name).then(|| {
        edition_parcels(name)
            .into_iter()
            .filter(|(pnu, _, _)| {
                codes.contains(&pnu[..10]) && lots.is_none_or(|lots| lots.contains(&pnu[10..]))
            })
            .collect()
    })
}

type Labels = BTreeMap<String, String>;

/// ({code: its edition pair}, {code: what it waits for}).
fn editions_of(evidence: &Evidence) -> anyhow::Result<(Labels, Labels)> {
    let Evidence::Editions { by_code, awaiting } = evidence else {
        bail!("edition evidence is per code");
    };
    let labels = by_code
        .iter()
        .map(|(code, jibun)| (code.clone(), jibun.label.clone()))
        .collect();
    Ok((labels, awaiting.clone()))
}

#[test]
fn two_changes_are_paired_across_their_own_edition_pairs() -> anyhow::Result<()> {
    let rows = two_changes();
    let editions = ["209902", "209906", "209910"];
    let jibun = super::edition_evidence(&rows, &edition_contract(&editions), |n, c, l| {
        Ok(table_holding(&editions, n, c, l))
    })?;
    let (labels, awaiting) = editions_of(&jibun)?;
    assert!(awaiting.is_empty(), "{awaiting:?}");
    assert_eq!(
        labels["9711010100"],
        "vworldkr__parcel-209902->vworldkr__parcel-209906"
    );
    assert_eq!(
        labels["9811010100"],
        "vworldkr__parcel-209906->vworldkr__parcel-209910"
    );
    let pairing = &serde_json::from_str::<Value>(CONTRACT_JSON)?["pairing"];
    let result = pair_changes(
        &rows,
        PairingInputs {
            decided: &[],
            jibun: &jibun,
            official_links: None,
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
        },
    )?;
    let got: BTreeMap<&str, &str> = result
        .pairs
        .iter()
        .map(|pair| (pair.old_code.as_str(), pair.new_code.as_str()))
        .collect();
    assert_eq!(got["9711010100"], "9711010300");
    assert_eq!(got["9811010100"], "9811010300");
    assert!(result.review.is_empty(), "{:?}", result.review);
    Ok(())
}

#[test]
fn a_change_whose_edition_is_missing_waits_and_names_it() -> anyhow::Result<()> {
    let rows = two_changes();
    // The contract lacks the edition after autumn.
    let held = ["209902", "209906"];
    let (labels, awaiting) = editions_of(&super::edition_evidence(
        &rows,
        &edition_contract(&held),
        |n, c, l| Ok(table_holding(&held, n, c, l)),
    )?)?;
    assert!(labels.contains_key("9711010100"));
    assert_eq!(
        awaiting["9811010100"],
        "needs a parcel edition extracted after 20990901; the source contract holds none"
    );
    // 심은 누락: the contract knows the autumn edition but the parcel table has not loaded it.
    let (_, awaiting) = editions_of(&super::edition_evidence(
        &rows,
        &edition_contract(&["209902", "209906", "209910"]),
        |n, c, l| Ok(table_holding(&held, n, c, l)),
    )?)?;
    assert_eq!(
        awaiting["9811010100"],
        "needs parcel edition 209910 (vworldkr__parcel-209910), which is not loaded into the parcel table"
    );
    Ok(())
}

#[test]
fn only_leaf_codes_with_their_day_are_evidence_and_only_valid_pnus_are_lots() {
    let mut rows = two_changes();
    rows.push(TableRow {
        region_cd: "9812010100".to_owned(),
        status: "폐지".to_owned(),
        ..TableRow::default()
    });
    let (before, after) = super::evidence_codes(&rows);
    assert_eq!(
        before.into_iter().collect::<Vec<_>>(),
        ["9711010100", "9811010100"]
    );
    assert_eq!(
        after.into_iter().collect::<Vec<_>>(),
        ["9711010300", "9811010300"]
    );
    // The same lot under 대장구분 1 and under 0, which no PNU carries.
    let parcels =
        ["1", "0"].map(|kind| (format!("9711010100{kind}00010000"), "대".to_owned(), 1.0));
    let sets = super::land_sets(&parcels, None);
    assert_eq!(sets.len(), 1, "a 대장구분 0 is not a PNU");
    assert_eq!(sets["9711010100"].keys().collect::<Vec<_>>(), ["100010000"]);
}

#[test]
fn the_runs_other_inputs_are_read_as_the_python_rules_read_them() -> anyhow::Result<()> {
    let rows = super::snapshot_rows(&serde_json::json!([
        {"region_cd": "9711010100", "status": "폐지", "abolished_date": "20990301", "created_date": null}
    ]))?;
    assert_eq!(rows[0].created_date, "");
    assert!(super::snapshot_rows(&serde_json::json!([])).is_err());

    let pnu = |code: &str| format!("{code}100010000");
    let text = format!("{} {} 20990301\n\n", pnu("9711010100"), pnu("9711010300"));
    assert_eq!(
        super::official_links(&text)?,
        [(pnu("9711010100"), pnu("9711010300"), "20990301".to_owned())]
    );
    let Err(refused) = super::official_links(&format!("{} 20990301", pnu("9711010100"))) else {
        bail!("one PNU is not a link");
    };
    assert!(
        refused.to_string().contains("official-links.txt:1:"),
        "{refused}"
    );

    let export = serde_json::json!({
        "schema_version": super::DECISION_EXPORT_SCHEMA, "decision_count": 1,
        "decisions": [{"decision_id": 7, "decided_by": "steward-a", "note": "확인",
                       "old_code": "9711010100", "new_code": "9711010300"}]});
    let [(name, decision)] = &super::db_decisions(&export)?[..] else {
        bail!("one decision");
    };
    assert_eq!(name, "db:7");
    assert_eq!(
        (
            decision.steward.as_str(),
            decision.reason.as_str(),
            decision.approve.as_slice()
        ),
        (
            "steward-a",
            "확인",
            &["9711010100=9711010300".to_owned()][..]
        )
    );
    let mut torn = export;
    torn["decision_count"] = 2.into();
    assert!(super::db_decisions(&torn).is_err());

    let now =
        chrono::DateTime::parse_from_rfc3339("2099-01-02T03:04:05Z")?.with_timezone(&chrono::Utc);
    assert_eq!(
        super::pairing_run_id("bronze/record", now),
        "code-go-kr-pairing:bronze/record:20990102T030405Z"
    );
    Ok(())
}

#[test]
fn a_validating_run_reports_what_it_would_append_and_writes_nothing() -> anyhow::Result<()> {
    let rows = two_changes();
    let editions = ["209902", "209906", "209910"];
    let mut parcel_source = edition_contract(&editions);
    parcel_source["served_edition"] = "209902".into();
    parcel_source["editions"]["209902"]["objects"] = serde_json::json!([]);
    let jibun = super::edition_evidence(&rows, &parcel_source, |n, c, l| {
        Ok(table_holding(&editions, n, c, l))
    })?;
    let now =
        chrono::DateTime::parse_from_rfc3339("2099-12-01T00:00:00Z")?.with_timezone(&chrono::Utc);
    let inputs = super::ValidateInputs {
        rows: &rows,
        recorded: &[],
        parcel_source: &parcel_source,
        decisions: &[],
        official_links: None,
        table_source_record_id: "synthetic/record",
        now,
    };
    let summary = super::validate_summary(&super::judge_run(
        &duckdb::Connection::open_in_memory()?,
        &inputs,
        &jibun,
    )?)?;
    assert_eq!(
        summary["run_id"],
        "code-go-kr-pairing:synthetic/record:20991201T000000Z"
    );
    let appended: BTreeSet<(String, String)> = summary["would_append"]
        .as_array()
        .context("would_append")?
        .iter()
        .map(|row| {
            (
                row["old_code"].as_str().unwrap_or_default().to_owned(),
                row["new_code"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    assert!(
        appended.contains(&("9711010100".to_owned(), "9711010300".to_owned())),
        "{appended:?}"
    );
    assert!(
        appended.contains(&("9811010100".to_owned(), "9811010300".to_owned())),
        "{appended:?}"
    );
    assert_eq!(summary["table_rows"], 8);
    Ok(())
}
