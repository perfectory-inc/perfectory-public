//! `compare-real-transaction-sources`: the 2-month equality check between the two Bronze sources of
//! `silver.real_transaction` (W101c, coordinator 2026-12-02), before Silver reads the data.go.kr
//! RTMS API Bronze only.
//!
//! For each kind and month asked, it takes the newest rt.molit.go.kr export
//! (`rtmolitgokr__<kind>`, `…/period=YYYY-MM/…`) and the newest RTMS API object
//! (`datagokr__<kind>`, `…-YYYYMM--sha256-…`), and stages both exactly as the load would, in one
//! `DuckDB` stage that commits nothing: the same reader of names (`stage_export`, one per format),
//! the same 법정동 resolver (`address_codes`) and the same placement on the served parcels
//! (`place_export`) at the reference tables' heads. It then reports, per kind and month and per
//! source: rows, cancelled deals, the amount sums, the rows resolved to a 법정동 and to a PNU (with
//! the shares), and the rejected lines by reason; and the rows one source holds that the other does
//! not, matched as a multiset on the deal's own fields (day, 법정동, lot, areas, amounts, floor,
//! cancellation), the first differing ones of each kind and month printed as
//! `real-transaction-source-difference {json}` lines.
//!
//! Read-only: R2 with the lakehouse reader keys, the catalog (the lane's Lakekeeper client on AWS)
//! at its heads. It runs as the attended check `real_transaction_source_compare` (a person starts it
//! in Dagster); its lines are the run's log. The last stdout lines are
//! `real-transaction-source-compare-json {json}` and `foundation-job-outcome unchanged`; under
//! Dagster Pipes the outcome carries that summary, so it is the check's metadata (`checked`).

use std::{collections::BTreeSet, path::PathBuf, time::Instant};

use anyhow::{ensure, Context};
use foundation_outbox::object_storage::{R2InventoryRequest, R2ObjectStorageConfig};
use foundation_outbox::{ObjectStorageService, R2ObjectStorage};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    place_identity_stage::{CODE_CHANGE_TABLE, DONG_NAME_TABLE, PARCEL_TABLE},
    rt_molit_silver_stage::{
        load_reference, place_export, read_parcels, stage_export, ObjectFormat, Pins,
        PlannedObject, RtMolitSource, API_SOURCE_PREFIX, TABLE,
    },
};
use serde_json::{json, Value};

use crate::onbid_silver_load::{contract, pinned, seconds, served_snapshot_id};
use crate::public_data_control_support::{optional_env_value, required_env_value};

const PREFIX: &str = "FOUNDATION_PLATFORM_RT_COMPARE";
const BULK_SOURCE_PREFIX: &str = "rtmolitgokr__";
/// The differing rows printed per kind and month, at most.
const DIFFERENCES_PER_MONTH: usize = 50;

/// One object the check stages.
struct Side {
    object: PlannedObject,
    side: &'static str,
}

/// The newest object under `prefix` whose key names `month` the way `format` names it.
async fn newest(
    storage: &R2ObjectStorage,
    prefix: &str,
    month: &str,
    format: ObjectFormat,
) -> anyhow::Result<Option<(String, String)>> {
    let listed = storage
        .inventory_audit(R2InventoryRequest::new(Some(prefix), None)?)
        .await?;
    let period = format!("period={}-{}/", &month[..4], &month[4..]);
    let api = format!("-{month}--sha256-");
    Ok(listed
        .objects()
        .iter()
        .filter(|object| match format {
            ObjectFormat::ExportCsv => object.key.contains(&period),
            ObjectFormat::ApiPages => object.key.contains(&api),
        })
        .max_by(|a, b| (&a.last_modified, &a.key).cmp(&(&b.last_modified, &b.key)))
        .map(|object| {
            (
                object.key.clone(),
                object.last_modified.clone().unwrap_or_default(),
            )
        }))
}

/// The check's settings: the months (`YYYYMM`) and the kinds, all the RTMS kinds unless named.
fn asked(source: &RtMolitSource) -> anyhow::Result<(Vec<String>, Vec<String>)> {
    let months = required_env_value(&format!("{PREFIX}_MONTHS"))?
        .split(',')
        .map(|month| month.trim().to_owned())
        .filter(|month| !month.is_empty())
        .collect::<Vec<_>>();
    ensure!(
        !months.is_empty()
            && months
                .iter()
                .all(|month| month.len() == 6 && month.bytes().all(|byte| byte.is_ascii_digit())),
        "{PREFIX}_MONTHS must name months as YYYYMM, comma-separated"
    );
    let known = source.api_fields.kinds();
    let kinds = match optional_env_value(&format!("{PREFIX}_DATASETS"))? {
        Some(list) => list
            .split(',')
            .map(|kind| kind.trim().to_owned())
            .filter(|kind| !kind.is_empty())
            .collect::<Vec<_>>(),
        None => known.iter().map(|kind| (*kind).to_owned()).collect(),
    };
    for kind in &kinds {
        ensure!(
            known.contains(kind.as_str()) && source.datasets.contains(kind),
            "{kind} is not a kind both sources carry"
        );
    }
    Ok((months, kinds))
}

/// `compare-real-transaction-sources`.
///
/// # Errors
/// A setting is missing or malformed, an object cannot be listed or read, the catalog or the stage
/// fails, or a kind and month has no object in one of the sources.
#[allow(clippy::too_many_lines)] // the check in its order: pick, stage, place, compare, report
pub(crate) async fn run() -> anyhow::Result<()> {
    let started = Instant::now();
    let output = PathBuf::from(required_env_value(&format!("{PREFIX}_OUTPUT_DIR"))?);
    std::fs::create_dir_all(&output)
        .with_context(|| format!("failed to create {}", output.display()))?;
    let source = RtMolitSource::compiled()?;
    let (months, kinds) = asked(&source)?;
    let storage = R2ObjectStorage::from_config(
        R2ObjectStorageConfig::lakehouse_reader_from_env()
            .context("cannot configure the lakehouse reader")?,
    );
    let mut sides = Vec::new();
    for kind in &kinds {
        for month in &months {
            for (side, prefix, format) in [
                ("bulk", BULK_SOURCE_PREFIX, ObjectFormat::ExportCsv),
                ("api", API_SOURCE_PREFIX, ObjectFormat::ApiPages),
            ] {
                let listing = format!("bronze/source={prefix}{kind}/");
                let (key, landed) = newest(&storage, &listing, month, format)
                    .await?
                    .with_context(|| format!("{listing} holds no object of {month}"))?;
                let path = output.join(format!("{side}-{kind}-{month}.object"));
                std::fs::write(&path, storage.read_object_bytes(&key).await?)
                    .with_context(|| format!("cannot write {}", path.display()))?;
                sides.push(Side {
                    object: PlannedObject {
                        object_key: key,
                        dataset: kind.clone(),
                        month: month.clone(),
                        source_snapshot_id: landed
                            .chars()
                            .filter(char::is_ascii_alphanumeric)
                            .take(15)
                            .collect(),
                        path,
                        format,
                    },
                    side,
                });
            }
        }
    }
    // The catalog the environment names: the current one, or Lakekeeper with the lane's client.
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    let pins = Pins {
        code_changes: pinned(&catalog, CODE_CHANGE_TABLE).await?,
        dong_names: pinned(&catalog, DONG_NAME_TABLE).await?,
        parcels: pinned(&catalog, PARCEL_TABLE).await?,
        served_snapshot_id: served_snapshot_id()?,
    };
    let stage = DuckDbParquetStage::open_reading_lakehouse(&output, &LakehouseRead::from_env()?)?;
    let ingested = chrono::Utc::now().timestamp();
    load_reference(&stage, &pins)?;
    let mut staged = Vec::with_capacity(sides.len());
    for (index, side) in sides.iter().enumerate() {
        staged.push(stage_export(
            &stage,
            contract(TABLE)?,
            &side.object,
            index,
            (&source, ingested, &output),
        )?);
    }
    read_parcels(&stage, &pins, contract(PARCEL_TABLE)?, sides.len())?;
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE OR REPLACE TABLE cmp_rows (side VARCHAR, dataset_slug VARCHAR, deal_ym VARCHAR, deal_date DATE,
           legal_dong_code VARCHAR, pnu VARCHAR, jibun_raw VARCHAR, building_area_m2 DOUBLE, land_area_m2 DOUBLE,
           deal_amount_10k_krw BIGINT, deposit_10k_krw BIGINT, monthly_rent_10k_krw BIGINT, floor VARCHAR,
           cancelled BOOLEAN);
         CREATE OR REPLACE TABLE cmp_rejected (side VARCHAR, dataset_slug VARCHAR, deal_ym VARCHAR, reason VARCHAR);",
    )?;
    for (index, side) in sides.iter().enumerate() {
        place_export(&stage, contract(TABLE)?, &side.object, index, ingested)?;
        connection.execute_batch(&format!(
            "INSERT INTO cmp_rows SELECT '{side}', dataset_slug, deal_ym, deal_date, legal_dong_code, pnu, jibun_raw,
               building_area_m2, land_area_m2, deal_amount_10k_krw, deposit_10k_krw, monthly_rent_10k_krw, floor,
               cancelled FROM rt_staged;
             INSERT INTO cmp_rejected SELECT '{side}', dataset_slug, deal_ym, split_part(reason, ':', 1) FROM rt_rejected_{index};",
            side = side.side,
        ))?;
    }
    let per_side = connection
        .prepare(
            "SELECT dataset_slug, deal_ym, side, count(*), count(*) FILTER (WHERE cancelled),
                    coalesce(sum(deal_amount_10k_krw), 0), coalesce(sum(deposit_10k_krw), 0),
                    coalesce(sum(monthly_rent_10k_krw), 0),
                    count(*) FILTER (WHERE legal_dong_code IS NOT NULL), count(*) FILTER (WHERE pnu IS NOT NULL)
             FROM cmp_rows GROUP BY ALL ORDER BY ALL",
        )?
        .query_map([], |row| {
            Ok(json!({
                "kind": row.get::<_, String>(0)?, "month": row.get::<_, String>(1)?, "side": row.get::<_, String>(2)?,
                "rows": row.get::<_, i64>(3)?, "cancelled": row.get::<_, i64>(4)?,
                "deal_amount_10k_krw": row.get::<_, i64>(5)?, "deposit_10k_krw": row.get::<_, i64>(6)?,
                "monthly_rent_10k_krw": row.get::<_, i64>(7)?,
                "resolved_legal_dong": row.get::<_, i64>(8)?, "resolved_pnu": row.get::<_, i64>(9)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let rejected = connection
        .prepare("SELECT dataset_slug, deal_ym, side, reason, count(*) FROM cmp_rejected GROUP BY ALL ORDER BY ALL")?
        .query_map([], |row| {
            Ok(json!({"kind": row.get::<_, String>(0)?, "month": row.get::<_, String>(1)?,
                      "side": row.get::<_, String>(2)?, "reason": row.get::<_, String>(3)?,
                      "lines": row.get::<_, i64>(4)?}))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    // The rows as a multiset on the deal's own fields: what one source holds more often than the other.
    connection.execute_batch(
        "CREATE OR REPLACE TABLE cmp_keys AS
           SELECT dataset_slug, deal_ym, deal_date, legal_dong_code, coalesce(jibun_raw, '') AS jibun_raw,
                  round(building_area_m2, 2) AS building_area_m2, round(land_area_m2, 2) AS land_area_m2,
                  deal_amount_10k_krw, deposit_10k_krw, monthly_rent_10k_krw, coalesce(floor, '') AS floor, cancelled,
                  count(*) FILTER (WHERE side = 'bulk') AS bulk, count(*) FILTER (WHERE side = 'api') AS api
           FROM cmp_rows GROUP BY ALL;",
    )?;
    let differences = connection
        .prepare(
            "SELECT dataset_slug, deal_ym, sum(least(bulk, api)), sum(greatest(bulk - api, 0)), sum(greatest(api - bulk, 0))
             FROM cmp_keys GROUP BY ALL ORDER BY ALL",
        )?
        .query_map([], |row| {
            Ok(json!({"kind": row.get::<_, String>(0)?, "month": row.get::<_, String>(1)?,
                      "matched": row.get::<_, i64>(2)?, "only_bulk": row.get::<_, i64>(3)?,
                      "only_api": row.get::<_, i64>(4)?}))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let shown = connection
        .prepare(&format!(
            "SELECT to_json(differing)::VARCHAR FROM (SELECT * EXCLUDE (rank) FROM (
                 SELECT *, row_number() OVER (PARTITION BY dataset_slug, deal_ym ORDER BY deal_date, legal_dong_code, jibun_raw) AS rank
                 FROM cmp_keys WHERE bulk <> api) WHERE rank <= {DIFFERENCES_PER_MONTH} ORDER BY ALL) AS differing"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for line in &shown {
        println!("real-transaction-source-difference {line}");
    }
    let refused: Vec<Value> = sides
        .iter()
        .zip(&staged)
        .filter(|(_, staged)| staged.refused || staged.quarantined.is_some())
        .map(|(side, staged)| json!({"object": side.object.object_key, "quarantined": staged.quarantined}))
        .collect();
    let equal = refused.is_empty()
        && differences
            .iter()
            .all(|line| line["only_bulk"] == 0 && line["only_api"] == 0);
    let unrepresented: BTreeSet<&str> = staged
        .iter()
        .flat_map(|staged| staged.unrepresented_fields.iter().map(String::as_str))
        .collect();
    let summary = json!({
        "job": "compare-real-transaction-sources",
        "months": months,
        "kinds": kinds,
        "equal": equal,
        "per_side": per_side,
        "matched": differences,
        "rejected": rejected,
        "refused_or_quarantined": refused,
        "unmapped_fields": unrepresented,
        "differences_shown": shown.len(),
        "seconds": seconds(started),
    });
    println!("real-transaction-source-compare-json {summary}");
    foundation_publisher_core::pipes::outcome("unchanged", Some(&summary));
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{parse_command, Command};

    #[test]
    fn the_command_is_explicit() -> anyhow::Result<()> {
        assert_eq!(
            parse_command([
                "foundation-outbox-publisher",
                "compare-real-transaction-sources"
            ])?,
            Command::CompareRealTransactionSources
        );
        Ok(())
    }
}
