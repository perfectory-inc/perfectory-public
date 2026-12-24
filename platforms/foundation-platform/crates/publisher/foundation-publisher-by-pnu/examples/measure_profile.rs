//! Measurement only, never merged: the pack lane's own work on made-up documents, timed by step.
use std::time::Instant;

use foundation_publisher_by_pnu::by_pnu_pack::{Pack, PackIdentity, PackWriter};
use serde_json::{json, Value};

/// Times each step over the same made-up documents.
fn main() -> anyhow::Result<()> {
    let texts: Vec<String> = (0..1_000_u32)
        .map(|n| {
            let floors: Vec<Value> = (0..40_u32)
                .map(|f| json!({"floor": f, "use": format!("use-{}", (n * 7 + f) % 13), "area_m2": f64::from(n * 31 + f * 17) / 7.0, "structure": "made-up", "note": null}))
                .collect();
            json!({"building_id": format!("b-{n}"), "floors": floors}).to_string()
        })
        .collect();
    let (mut parse, mut write, mut pack, mut read) = (0.0, 0.0, 0.0, 0.0);
    let mut bytes = 0_usize;
    for round in 1..=40_u64 {
        let at = Instant::now();
        let values: Vec<Value> = texts
            .iter()
            .map(|text| serde_json::from_str(text))
            .collect::<Result<_, _>>()?;
        parse += at.elapsed().as_secs_f64();
        let at = Instant::now();
        let documents: Vec<Vec<u8>> = values
            .iter()
            .map(serde_json::to_vec)
            .collect::<Result<_, _>>()?;
        write += at.elapsed().as_secs_f64();
        let at = Instant::now();
        let mut writer = PackWriter::new(PackIdentity {
            lane: "building-by-pnu".to_owned(),
            section: "floors".to_owned(),
            generation: round,
            patch: None,
            unit: "9999999999".to_owned(),
            gold_table: "gold.building_panel".to_owned(),
            gold_iceberg_snapshot_id: "1".to_owned(),
        })?;
        for (n, document) in documents.iter().enumerate() {
            writer.push_document(&format!("9999999999{n:09}"), document)?;
        }
        let packed = writer.finish()?;
        pack += at.elapsed().as_secs_f64();
        let at = Instant::now();
        let held = Pack::read(&packed)?;
        for n in 0..documents.len() {
            let entry = held
                .find(&format!("9999999999{n:09}"))
                .ok_or_else(|| anyhow::anyhow!("no entry"))?;
            bytes += held.document(entry)?.map_or(0, |document| document.len());
        }
        read += at.elapsed().as_secs_f64();
    }
    println!("parse {parse:.2} write {write:.2} pack {pack:.2} read {read:.2} bytes {bytes}");
    Ok(())
}
