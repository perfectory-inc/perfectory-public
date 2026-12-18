//! The launch check of the data API (`served_matches_gold`): a sample of the place registry's current
//! parcels of one 시도 (or 시군구) is asked of the public API's lookup, and each must lead to the place
//! Gold gives its PNU. Reads only.

use std::time::Duration;

use anyhow::Context;
use foundation_publisher_core::pipes::ServedVsGold;
use foundation_publisher_silver::duckdb::Connection;
use foundation_publisher_silver::duckdb_parquet_stage::{table_at, with_contract_columns};
use lakehouse_domain::{CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE};

use super::IndexContract;
use crate::gold_versions_support::contract as table_contract;

/// Parcels of the area the API is asked for.
const LIVE_SAMPLE: usize = 100;
/// Between two asks: the edge allows a visitor 120 requests in 10 seconds (contract api_edge.rate_limit).
const PACE: Duration = Duration::from_millis(120);
// acceptance-gates: not a bound, how many differing parcels the report names.
const NAMED_DIFFERING: usize = 20;

/// Up to [`LIVE_SAMPLE`] (PNU, place id) of the registry's current parcels whose PNU starts with
/// `area`, at snapshot `head`, the same sample for the same snapshot.
pub(super) fn sample(
    connection: &Connection,
    contract: &IndexContract,
    head: i64,
    area: &str,
) -> anyhow::Result<Vec<(String, String)>> {
    let copy = &contract.parcels;
    let pinned = table_at(
        &copy.registry,
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    let source = with_contract_columns(connection, table_contract(&copy.registry)?, &pinned)?;
    let current = table_contract(&copy.registry)?
        .current_rows_sql_template()
        .with_context(|| format!("{} keeps no versions per key", copy.registry))?
        .replace(CURRENT_ROWS_COLUMNS, "current_code, place_id, status")
        .replace(CURRENT_ROWS_SOURCE, &source)
        .replace(
            CURRENT_ROWS_FILTER,
            // Whole keys only (a filter on the code would drop a renumbered parcel's newest version):
            // the 시도 is the registry's scope, its partition; `area` is digits only (the run checks it).
            &format!("unit = '{}' AND scope = '{}'", copy.unit, &area[..2]),
        );
    let mut statement = connection.prepare(&format!(
        "SELECT current_code, place_id FROM ({current}) \
         WHERE status = ? AND starts_with(current_code, '{area}') ORDER BY hash(place_id), place_id LIMIT {LIVE_SAMPLE}"
    ))?;
    let rows = statement.query_map([copy.status.as_str()], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// What the lookup answered for one PNU: its status and `Location`.
pub(super) type Answer = Option<(u16, Option<String>)>;

/// The sample held to the API's answers (`None`: no answer at all).
pub(super) fn judged(
    area: &str,
    gold_snapshot: &str,
    asked: &[(String, String)],
    answers: &[Answer],
) -> anyhow::Result<ServedVsGold> {
    let (mut equal, mut answered, mut drifted, mut differing) = (0_u64, 0_u64, 0_u64, Vec::new());
    for ((pnu, place_id), answer) in asked.iter().zip(answers) {
        let Some((303, location)) = answer else {
            continue;
        };
        answered += 1;
        if location.as_deref() == Some(format!("/v1/places/{place_id}").as_str()) {
            equal += 1;
        } else {
            drifted += 1;
            differing.push(format!("{pnu}: led to {location:?}, Gold gives {place_id}"));
        }
    }
    differing.truncate(NAMED_DIFFERING);
    let compared = u64::try_from(asked.len())?;
    Ok(ServedVsGold {
        prefix: area.to_owned(),
        gold_snapshot: gold_snapshot.to_owned(),
        held: compared > 0 && equal == compared,
        compared,
        equal,
        live_asked: compared,
        live_answered: answered,
        live_drifted: drifted,
        live_failed: compared - answered,
        differing,
    })
}

/// Asks `base_url`'s lookup for each sampled PNU, a redirect not followed.
pub(super) async fn ask(base_url: &str, asked: &[(String, String)]) -> anyhow::Result<Vec<Answer>> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut answers = Vec::with_capacity(asked.len());
    for (pnu, _) in asked {
        let url = format!(
            "{}/v1/places:lookup?pnu={pnu}",
            base_url.trim_end_matches('/')
        );
        answers.push(http.get(&url).send().await.ok().map(|answer| {
            let location = answer
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned);
            (answer.status().as_u16(), location)
        }));
        tokio::time::sleep(PACE).await;
    }
    Ok(answers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_sampled_parcel_must_lead_to_the_place_gold_gives_it() -> anyhow::Result<()> {
        let asked = vec![
            ("9999910100100010001".to_owned(), "place-a".to_owned()),
            ("9999910100100010002".to_owned(), "place-b".to_owned()),
            ("9999910100100010003".to_owned(), "place-c".to_owned()),
        ];
        let all_right: Vec<Answer> = asked
            .iter()
            .map(|(_, place)| Some((303, Some(format!("/v1/places/{place}")))))
            .collect();
        let held = judged("99999", "synthetic-1", &asked, &all_right)?;
        assert!(held.held);
        assert_eq!((held.compared, held.equal, held.live_failed), (3, 3, 0));

        let wrong = vec![
            all_right[0].clone(),
            Some((303, Some("/v1/places/place-x".to_owned()))),
            Some((404, None)),
        ];
        let broke = judged("99999", "synthetic-1", &asked, &wrong)?;
        assert!(!broke.held);
        assert_eq!(
            (
                broke.equal,
                broke.live_answered,
                broke.live_drifted,
                broke.live_failed
            ),
            (1, 2, 1, 1)
        );
        assert_eq!(broke.differing.len(), 1);
        assert!(
            !judged("99999", "synthetic-1", &[], &[])?.held,
            "nothing compared is not held"
        );
        Ok(())
    }
}
