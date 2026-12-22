//! The building section pack lane end to end on a local store: bake, the
//! first publish, a patch with a changed document and a tombstone (gate 다), a section re-baked
//! alone and the patches after it, and a planted failure for every gate. PNUs and snapshot ids sit in the repository-reserved synthetic
//! namespaces (`tools/semgrep/rules/public-repository-safety.yml`).
//!
//! The same run writes the golden packs and documents the gateway Worker's tests read
//! (`services/foundation-by-pnu-gateway/test/fixtures/section-packs/`), so the Rust writer and
//! the TypeScript reader are held to one set of bytes.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use serde_json::{json, Map as JsonMap, Value as JsonValue};
use sha2::{Digest, Sha256};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::super::building_document::{
    self, GoldSnapshotProvenance, BUILDING_DOCUMENT_SCHEMA_VERSION,
};
use super::bake::{self, BakeConfig, PackExportSummary};
use super::live;
use super::publish::{self, ChangeSetPaths, PublishConfig};
use super::read::{self, PackView, Resolved};
use super::sample;
use super::sections::{self, PackDocument, PackProvenance, Renderer, KNOWN_SECTIONS};
use crate::by_pnu_gateway_contract::{section_pack_policy, ByPnuLane};
use crate::by_pnu_pack::tests::assert_golden;
use crate::by_pnu_serving_manifest::{ServedManifest, ServingManifest};
use crate::by_pnu_serving_patch_export::PatchTarget;
use crate::by_pnu_serving_store::ByPnuServingStore;
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;
use crate::r2_layout::{by_pnu, by_pnu_packs};

pub(super) const LANE: ByPnuLane = ByPnuLane::Building;
/// The Spark fixture row's PNU: one building with a floor and a priced unit, one unlinked unit.
const PNU_A: &str = "9999900000100000000";
/// A PNU with no building rows at all.
const PNU_B: &str = "9999900000100010000";
/// A PNU of another legal dong.
const PNU_C: &str = "9999900001100000000";
const UNIT: &str = "9999900000";
const SNAPSHOT: &str = "999990000000000001";
const NEXT_SNAPSHOT: &str = "999990000000000002";
const LATER_SNAPSHOT: &str = "999990000000000003";

struct Lane {
    root: PathBuf,
    store: ByPnuServingStore,
    gateway: MockServer,
    work: PathBuf,
    /// The installed release whose job list and AWS contract the first pack publish reads.
    release: PathBuf,
    /// The day the Gold of the next publish reflects each source dataset through.
    editions: std::collections::BTreeMap<String, Option<chrono::NaiveDate>>,
}

impl Drop for Lane {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = std::fs::remove_dir_all(&self.work);
    }
}

/// The place of a test PNU.
///
/// One synthetic place a PNU, named by its last 12 digits.
fn place_of(pnu: &str) -> String {
    format!("99999999-9999-5999-9999-{}", &pnu[7..])
}

/// The pack key of a test PNU's document: its dong, its place, then the PNU.
fn key_of(pnu: &str) -> String {
    by_pnu_packs::place_key(&pnu[..10], &place_of(pnu), pnu)
}

/// The resolver columns a Gold row carries (`place_id`, `place_unit`, `place_code_until`).
///
/// The PNU's own place, of its dong, its code current.
fn placed(mut row: JsonMap<String, JsonValue>) -> JsonMap<String, JsonValue> {
    let pnu = row["pnu"].as_str().unwrap_or_default().to_owned();
    row.insert("place_id".to_owned(), json!(place_of(&pnu)));
    row.insert("place_unit".to_owned(), json!(&pnu[..10]));
    row.insert("place_code_until".to_owned(), JsonValue::Null);
    row
}

fn spark_row() -> anyhow::Result<JsonMap<String, JsonValue>> {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")?;
    let path = Path::new(&manifest_dir)
        .join("../../../scripts/lakehouse/tests/fixtures/building_panel_gold_row.json");
    Ok(placed(serde_json::from_slice(&std::fs::read(path)?)?))
}

fn empty_row(pnu: &str) -> JsonMap<String, JsonValue> {
    placed(JsonMap::from_iter([
        ("pnu".to_owned(), json!(pnu)),
        ("buildings_json".to_owned(), json!("[]")),
        ("unlinked_units_json".to_owned(), json!("[]")),
    ]))
}

/// What a patch deleting `pnus` removes: each PNU's key under its place, as the scan finds it.
fn removed_of(pnus: &[&str]) -> std::collections::BTreeMap<String, (String, String)> {
    pnus.iter()
        .map(|pnu| ((*pnu).to_owned(), (pnu[..10].to_owned(), key_of(pnu))))
        .collect()
}

/// The Spark row with its first unit's newest price changed: one changed document.
fn changed_row() -> anyhow::Result<JsonMap<String, JsonValue>> {
    let mut row = spark_row()?;
    let buildings = row["buildings_json"]
        .as_str()
        .context("buildings_json")?
        .replace("35000000", "37000000");
    row.insert("buildings_json".to_owned(), json!(buildings));
    Ok(row)
}

/// An installed release whose AWS lane bakes `lane` by its inputs, paused (or not).
pub(super) fn write_installed_release(
    root: &Path,
    lane: ByPnuLane,
    paused: bool,
) -> anyhow::Result<()> {
    let job = "by_pnu_synthetic_bake";
    for (file, document) in [
        (
            "config/aws-platform.contract.json",
            json!({"collect": {"lanes": {job: {
                "command": "run-by-pnu-bake",
                "environment": {"LANE": lane.name()},
                "paused": paused,
            }}}}),
        ),
        (
            "orchestration/jobs.v1.json",
            json!({"aws_jobs": [{"id": job, "started_by": "inputs"}]}),
        ),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().context("a file under the release")?)?;
        std::fs::write(path, serde_json::to_vec(&document)?)?;
    }
    Ok(())
}

fn provenance(snapshot: &str) -> GoldSnapshotProvenance {
    GoldSnapshotProvenance {
        table: sections::gold_table(LANE).table_name.as_str().to_owned(),
        iceberg_snapshot_id: snapshot.to_owned(),
        metadata_location: "s3://fixture/metadata.json".to_owned(),
        manifest_list_location: "s3://fixture/manifest.avro".to_owned(),
    }
}

fn pack_provenance(snapshot: &str) -> PackProvenance {
    let provenance = provenance(snapshot);
    PackProvenance {
        table: provenance.table,
        iceberg_snapshot_id: provenance.iceberg_snapshot_id,
        metadata_location: provenance.metadata_location,
        manifest_list_location: provenance.manifest_list_location,
    }
}

fn as_pack(
    document: &super::super::building_document::BuildingByPnuDocument,
) -> anyhow::Result<PackDocument> {
    Ok(PackDocument::whole(
        key_of(&document.pnu),
        document.to_bytes()?,
    ))
}

fn object(row: &JsonMap<String, JsonValue>, snapshot: &str) -> anyhow::Result<Vec<u8>> {
    let document = building_document::document(&provenance(snapshot), row)?;
    document.to_bytes()
}

impl Lane {
    /// A building lane serving objects of `rows` at base generation 1, as it does today.
    async fn serving_objects(
        label: &str,
        rows: &[JsonMap<String, JsonValue>],
    ) -> anyhow::Result<Self> {
        let id = uuid::Uuid::now_v7();
        let root =
            std::env::temp_dir().join(format!("foundation-platform-section-packs-{label}-{id}"));
        let work = std::env::temp_dir().join(format!(
            "foundation-platform-section-packs-work-{label}-{id}"
        ));
        std::fs::create_dir_all(&root)?;
        std::fs::create_dir_all(&work)?;
        let store =
            ByPnuServingStore::open(LANE, &ProfileStoreConfig::Local { root: root.clone() })?;
        for row in rows {
            let pnu = row["pnu"].as_str().context("pnu")?;
            let body = object(row, SNAPSHOT)?;
            // As the per-PNU bake before the packs left it.
            let path = root.join(by_pnu::object_key(LANE, 1, pnu)?);
            std::fs::create_dir_all(path.parent().context("an object's directory")?)?;
            std::fs::write(path, body)?;
        }
        let manifest = ServingManifest {
            schema_version: 2,
            unit: LANE.unit().to_owned(),
            base_generation: 1,
            base_object_count: u64::try_from(rows.len())?,
            document_schema_version: BUILDING_DOCUMENT_SCHEMA_VERSION.to_owned(),
            gold_table: sections::gold_table(LANE).table_name.as_str().to_owned(),
            gold_iceberg_snapshot_id: SNAPSHOT.to_owned(),
            reflected_gold_iceberg_snapshot_id: SNAPSHOT.to_owned(),
            pnu_prefix_length: crate::by_pnu_gateway_contract::by_pnu_serving_patch_policy()?
                .pnu_prefix_length,
            patches: Vec::new(),
            object_count: u64::try_from(rows.len())?,
            published_at_utc: "2026-01-01T00:00:00Z".to_owned(),
            verified_rebase: None,
            reflected_gold_snapshot_tag: None,
            section_packs: None,
            hold: None,
        };
        let body = manifest.to_bytes()?;
        let sha = format!("{:x}", Sha256::digest(&body));
        store
            .write_manifest(by_pnu::manifest_key(LANE)?, &body, &sha, None)
            .await?;
        let gateway = MockServer::start().await;
        serve_capabilities(&gateway, &[1, 2, 3]).await;
        let release = work.join("release");
        write_installed_release(&release, LANE, false)?;
        Ok(Self {
            root,
            store,
            gateway,
            work,
            release,
            editions: std::collections::BTreeMap::new(),
        })
    }

    fn output(&self) -> ProfileStoreConfig {
        ProfileStoreConfig::Local {
            root: self.root.clone(),
        }
    }

    async fn bake(
        &self,
        rows: &[JsonMap<String, JsonValue>],
        snapshot: &str,
        patch: Option<(u64, &[&str], &[&str])>,
    ) -> anyhow::Result<PackExportSummary> {
        self.bake_sections(rows, snapshot, patch, &LANE.section_packs()?.sections, 1)
            .await
    }

    fn summaries(&self, name: &str, summaries: &[&PackExportSummary]) -> anyhow::Result<PathBuf> {
        let dir = self.work.join(name);
        std::fs::create_dir_all(&dir)?;
        for (index, summary) in summaries.iter().enumerate() {
            std::fs::write(
                dir.join(format!("{index}.json")),
                serde_json::to_vec(summary)?,
            )?;
        }
        Ok(dir)
    }

    async fn publish(
        &self,
        summaries: PathBuf,
        snapshot: &str,
        change_set: Option<ChangeSetPaths>,
    ) -> anyhow::Result<crate::by_pnu_section_pack_manifest::SectionPacksState> {
        self.publish_with(Some(summaries), snapshot, 2, change_set)
            .await
    }

    /// A publish of a Gold snapshot whose catalog records `gold_rows` rows.
    async fn publish_with(
        &self,
        summaries: Option<PathBuf>,
        snapshot: &str,
        gold_rows: u64,
        change_set: Option<ChangeSetPaths>,
    ) -> anyhow::Result<crate::by_pnu_section_pack_manifest::SectionPacksState> {
        let config = PublishConfig {
            lane: LANE,
            output: self.output(),
            summary_dir: summaries,
            expected_gold_snapshot: snapshot.to_owned(),
            gold_record_count: Some(gold_rows),
            installed_release: self.release.clone(),
            change_set,
            numbers: None,
            editions: self.editions.clone(),
        };
        publish::publish(&config, &self.store, &self.gateway.uri()).await
    }

    /// Bakes generation 1 of `rows` and publishes it: the lane's first packs.
    async fn cut_over(&self, rows: &[JsonMap<String, JsonValue>]) -> anyhow::Result<()> {
        let base = self.bake(rows, SNAPSHOT, None).await?;
        let summaries = self.summaries("cut-over", &[&base])?;
        self.publish(summaries, SNAPSHOT, None).await?;
        Ok(())
    }

    fn pack_keys(&self, section: &str, generation: u64, patch: Option<u64>) -> Vec<PathBuf> {
        by_pnu_packs::pack_key(LANE, section, generation, patch, UNIT)
            .map(|key| self.root.join(key))
            .into_iter()
            .filter(|path| path.exists())
            .collect()
    }

    async fn live(&self) -> anyhow::Result<ServedManifest> {
        ServedManifest::parse(LANE, &self.store.read_manifest().await?.0)
    }

    async fn answer(&self, pnu: &str) -> anyhow::Result<Resolved> {
        let state = self
            .live()
            .await?
            .section_packs
            .context("packs are published")?;
        let view = PackView::served(&self.store, LANE, &state).await?;
        let dong = by_pnu_packs::unit_of(pnu)?;
        let mut bases = BTreeSet::new();
        for section in &view.sections {
            let listed = self
                .store
                .list_pack_keys(&section.name, section.generation, None)
                .await?;
            for unit in section.parts.units_of_dong(dong)? {
                if listed.contains(&by_pnu_packs::pack_key(
                    LANE,
                    &section.name,
                    section.generation,
                    None,
                    &unit,
                )?) {
                    bases.insert((section.name.clone(), unit));
                }
            }
        }
        let packs = read::load_unit(&self.store, &view, dong, &|name, unit| {
            bases.contains(&(name.to_owned(), unit.to_owned()))
        })
        .await?;
        read::resolve(&packs, &key_of(pnu))
    }
}

async fn serve_capabilities(gateway: &MockServer, versions: &[u32]) {
    gateway.reset().await;
    Mock::given(method("GET"))
        .and(path(
            LANE.policy()
                .map(|p| p.request_path.capabilities.clone())
                .unwrap_or_default(),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "unit": LANE.unit(),
            "manifest_schema_versions": versions,
        })))
        .mount(gateway)
        .await;
}

fn joined(resolved: Resolved) -> anyhow::Result<Vec<u8>> {
    match resolved {
        Resolved::Document(fragments) => read::joined_bytes(
            LANE,
            &[crate::by_pnu_serving_manifest_publish::document_schema_version(LANE)],
            &fragments,
        ),
        other => anyhow::bail!("expected a document, got {other:?}"),
    }
}

/// A lane's first packs: baked beside the objects, published once the gateway and the bake are ready,
/// then a patch with a changed document and a tombstone. Writes the Worker's golden fixtures.
#[tokio::test]
async fn the_building_lane_cuts_over_to_packs_and_patches_them() -> anyhow::Result<()> {
    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let lane = Lane::serving_objects("cutover", &rows).await?;
    let base = lane.bake(&rows, SNAPSHOT, None).await?;
    for section in KNOWN_SECTIONS {
        let totals = base.totals.get(section).context("every section is baked")?;
        assert_eq!(
            (totals.packs, totals.documents, totals.tombstones),
            (1, 2, 0),
            "{section}"
        );
    }
    // A re-run of the same snapshot is idempotent; another snapshot into the generation is not.
    let again = lane.bake(&rows, SNAPSHOT, None).await?;
    assert!(again.packs.iter().all(|pack| pack.outcome == "reused"));
    assert!(
        lane.bake(&rows, NEXT_SNAPSHOT, None).await.is_err(),
        "a second snapshot mixed in"
    );

    // The bake compared every document with its object rendering before writing.
    assert_eq!((base.equality.compared, base.equality.equal), (2, 2));
    let summaries = lane.summaries("base", &[&base])?;
    // One more Gold row than was baked, a paused bake, a gateway that does not read the block: each
    // refuses, and the manifest stays as it was.
    let before = lane.store.read_manifest().await?.0;
    assert!(lane
        .publish_with(Some(summaries.clone()), SNAPSHOT, 3, None)
        .await
        .is_err());
    // The installed release's bake of this lane is paused (runbook 7절).
    write_installed_release(&lane.release, LANE, true)?;
    let refused = lane
        .publish(summaries.clone(), SNAPSHOT, None)
        .await
        .err()
        .context("a first pack publish over a paused bake was accepted")?;
    assert!(format!("{refused:#}").contains("is paused"), "{refused:#}");
    write_installed_release(&lane.release, LANE, false)?;
    serve_capabilities(&lane.gateway, &[1, 2]).await;
    assert!(lane
        .publish(summaries.clone(), SNAPSHOT, None)
        .await
        .is_err());
    assert_eq!(
        lane.store.read_manifest().await?.0,
        before,
        "a refused publish wrote"
    );
    serve_capabilities(&lane.gateway, &[1, 2, 3]).await;

    let state = lane.publish(summaries, SNAPSHOT, None).await?;
    assert!(state.reflected_gold_snapshot_tag.is_some());
    let live = lane.live().await?;
    assert_eq!(
        (live.base_generation, live.object_count),
        (1, 2),
        "the v2 fields moved"
    );
    assert_eq!(live.section_packs.as_ref(), Some(&state));
    assert_eq!(
        joined(lane.answer(PNU_A).await?)?,
        object(&rows[0], SNAPSHOT)?
    );

    // Patch 1 changes A and deletes B.
    let changed = changed_row()?;
    let patch = lane
        .bake(
            std::slice::from_ref(&changed),
            NEXT_SNAPSHOT,
            Some((1, &[PNU_A], &[PNU_B])),
        )
        .await?;
    let change_set = write_change_set(
        &lane.work,
        (SNAPSHOT, NEXT_SNAPSHOT),
        (0, 1, 1),
        &[PNU_A],
        &[PNU_B],
    )?;
    let patch_dir = lane.summaries("patch", &[&patch])?;
    // Planted: the catalog records 2 rows for the next snapshot, but the packs would answer for
    // 1 after the delete. The patch is refused before the manifest moves.
    let drifted = lane
        .publish_with(
            Some(patch_dir.clone()),
            NEXT_SNAPSHOT,
            2,
            Some(change_set.clone()),
        )
        .await
        .err()
        .context("a patch that drifted from the Gold row count was published")?;
    assert!(
        format!("{drifted:#}").contains("holds 2 rows"),
        "{drifted:#}"
    );
    assert!(lane
        .live()
        .await?
        .section_packs
        .context("packs")?
        .patches
        .is_empty());
    let state = lane
        .publish_with(Some(patch_dir), NEXT_SNAPSHOT, 1, Some(change_set))
        .await?;
    assert_eq!(state.patches.len(), 1);
    assert_eq!(state.patches[0].units, vec![UNIT.to_owned()]);
    assert_eq!(state.document_count, 1);
    let patched = joined(lane.answer(PNU_A).await?)?;
    assert_eq!(patched, object(&changed, NEXT_SNAPSHOT)?);
    assert!(matches!(lane.answer(PNU_B).await?, Resolved::Tombstone));
    assert!(matches!(lane.answer(PNU_C).await?, Resolved::Absent));

    write_worker_golden(&lane, &rows, &changed)?;
    Ok(())
}

fn write_change_set(
    work: &Path,
    (baseline, current): (&str, &str),
    (new, upserts, deletes): (u64, u64, u64),
    upsert_pnus: &[&str],
    delete_pnus: &[&str],
) -> anyhow::Result<ChangeSetPaths> {
    let summary = work.join("change-set.json");
    std::fs::write(
        &summary,
        serde_json::to_vec(&json!({
            "quality_metrics": {"new_count": new, "upsert_count": upserts, "delete_count": deletes},
            "input": {"baseline_snapshot_id": baseline, "current_snapshot_id": current},
        }))?,
    )?;
    let upsert_path = work.join("upserts.txt");
    std::fs::write(&upsert_path, upsert_pnus.join("\n"))?;
    let delete_path = work.join("deletes.txt");
    std::fs::write(&delete_path, delete_pnus.join("\n"))?;
    Ok(ChangeSetPaths {
        summary,
        upserts: upsert_path,
        deletes: delete_path,
    })
}

/// The packs, manifest and documents the Worker's tests serve and expect.
fn write_worker_golden(
    lane: &Lane,
    rows: &[JsonMap<String, JsonValue>],
    changed: &JsonMap<String, JsonValue>,
) -> anyhow::Result<()> {
    for section in KNOWN_SECTIONS {
        for (patch, name) in [
            (None, format!("g1-{section}.pack")),
            (Some(1), format!("g1-p1-{section}.pack")),
        ] {
            let key = by_pnu_packs::pack_key(LANE, section, 1, patch, UNIT)?;
            assert_golden(&name, &std::fs::read(lane.root.join(key))?)?;
        }
    }
    // The served documents are kept as strings, exactly as the object lane served them; the
    // marker names the fixture's namespace for tools/semgrep/rules/public-repository-safety.yml.
    let documents = json!({
        "namespace": "synthetic: reserved 99999 PNUs, written by the section pack tests",
        "base": {
            PNU_A: String::from_utf8(object(&rows[0], SNAPSHOT)?)?,
            PNU_B: String::from_utf8(object(&rows[1], SNAPSHOT)?)?,
        },
        "patched": { PNU_A: String::from_utf8(object(changed, NEXT_SNAPSHOT)?)? },
    });
    let mut body = serde_json::to_vec_pretty(&documents)?;
    body.push(b'\n');
    assert_golden("documents.json", &body)
}

/// A dong is one pack whatever its size: a base bake no longer cuts a dong into
/// parts, so a dong past what the gateway once read whole is still one pack, named by no parts
/// index, published as an unparted block, read by head and range for every PNU, and a patch over
/// it writes that one pack.
#[tokio::test]
async fn a_large_dong_is_one_pack_read_by_head_and_range() -> anyhow::Result<()> {
    const ROWS: u32 = 9_000;
    let rows = (0..ROWS)
        .map(|n| empty_row(&format!("{UNIT}1{n:04}0000")))
        .collect::<Vec<_>>();
    let lane = Lane::serving_objects("one-pack", &rows).await?;
    let base = lane.bake(&rows, SNAPSHOT, None).await?;
    let policy = section_pack_policy()?;
    assert!(
        base.parts.is_empty(),
        "a base bake cut a dong: {:?}",
        base.parts
    );
    assert_eq!(
        base.packs
            .iter()
            .map(|pack| pack.unit.as_str())
            .collect::<Vec<_>>(),
        vec![UNIT]
    );
    assert!(
        base.packs[0].bytes > policy.read_path.whole_pack_max_bytes,
        "the dong is too small to show it: {} bytes",
        base.packs[0].bytes
    );
    assert_eq!(base.packs[0].documents, u64::from(ROWS));

    let summaries = lane.summaries("one-pack", &[&base])?;
    let state = lane
        .publish_with(Some(summaries), SNAPSHOT, u64::from(ROWS), None)
        .await?;
    assert_eq!(
        state.schema_version,
        policy.manifest_section_packs_schema_version
    );
    assert!(state.sections[0].parts.is_none());
    for n in [0_u32, 1, 1_234, ROWS - 1] {
        let pnu = format!("{UNIT}1{n:04}0000");
        assert!(
            matches!(lane.answer(&pnu).await?, Resolved::Document(_)),
            "{pnu}"
        );
    }

    let gone = format!("{UNIT}100070000");
    let patch = lane
        .bake(&[], NEXT_SNAPSHOT, Some((1, &[], &[gone.as_str()])))
        .await?;
    assert_eq!(
        patch
            .packs
            .iter()
            .map(|pack| pack.unit.as_str())
            .collect::<Vec<_>>(),
        vec![UNIT]
    );
    Ok(())
}

/// The 2026-10-28 stop: one building document past what one request may copy
/// refused the whole lane's bake six times and nothing was published. Now that document is baked
/// as pages that join back into it, a document no cut fits is withheld and named in the summary,
/// and the lane publishes an answer for every Gold row.
#[tokio::test]
async fn a_document_past_one_request_is_paged_and_the_lane_still_publishes() -> anyhow::Result<()> {
    let rows = vec![
        placed(building_document::tests::large_row(
            PNU_A, 4, 150, 10, 1_000,
        )?),
        placed(building_document::tests::large_row(
            PNU_B, 1, 1, 0, 600_000,
        )?),
        empty_row(PNU_C),
    ];
    let lane = Lane::serving_objects("paged", &rows).await?;
    let base = lane.bake(&rows, SNAPSHOT, None).await?;
    assert_eq!(base.exported_row_count, 3);
    assert_eq!(base.paged_documents, 1);
    let withheld_key = key_of(PNU_B);
    assert_eq!(
        base.withheld
            .iter()
            .map(|document| document.key.as_str())
            .collect::<Vec<_>>(),
        vec![withheld_key.as_str()]
    );
    let summaries = lane.summaries("paged", &[&base])?;
    lane.publish_with(Some(summaries), SNAPSHOT, 3, None)
        .await?;

    // The PNU's own path answers page 1; the pack's pages table holds the rest, and all of them
    // join back into the document the Gold row renders.
    let first: building_document::BuildingByPnuPage =
        serde_json::from_slice(&joined(lane.answer(PNU_A).await?)?)?;
    assert_eq!(first.page.index, 1);
    assert!(first.page.count >= 2, "{:?}", first.page);
    let key = by_pnu_packs::pack_key(LANE, sections::DOCUMENTS, 1, None, UNIT)?;
    let pack = crate::by_pnu_pack::Pack::read(&std::fs::read(lane.root.join(key))?)?;
    let entry = pack
        .find(&key_of(PNU_A))
        .context("A is in its dong's pack")?;
    let mut pages = Vec::new();
    for page in 1..=pack.page_count(entry) {
        let bytes = pack
            .page(entry, page)?
            .context("every counted page reads")?;
        pages.push(serde_json::from_slice(&bytes)?);
    }
    assert_eq!(usize::try_from(first.page.count)?, pages.len());
    assert_eq!(
        building_document::join_pages(&pages)?.to_bytes()?,
        object(&rows[0], SNAPSHOT)?
    );

    // The withheld document answers with the page that says so, not with nothing.
    let withheld: building_document::BuildingByPnuPage =
        serde_json::from_slice(&joined(lane.answer(PNU_B).await?)?)?;
    assert!(withheld
        .withheld
        .as_deref()
        .is_some_and(|reason| reason.starts_with("document_too_large")));
    assert_eq!(
        joined(lane.answer(PNU_C).await?)?,
        object(&rows[2], SNAPSHOT)?
    );
    Ok(())
}

/// The gate sample is a seeded draw: the same PNU always ranks the same, and about the contract's rate
/// of PNUs are candidates.
#[test]
fn the_gate_sample_is_seeded() -> anyhow::Result<()> {
    let per_million = section_pack_policy()?.gate_sample.candidates_per_million;
    let mut candidates = 0_u64;
    for n in 0..200_000_u64 {
        let pnu = format!("99999{:010}1{:08}", n % 9_999_999_999, n);
        candidates += u64::from(sample::is_sample_candidate_at(&pnu, per_million)?);
    }
    let expected = 200_000 * per_million / 1_000_000;
    assert!(
        candidates > expected / 2 && candidates < expected * 2,
        "{candidates} candidates where about {expected} were expected"
    );
    let ranked = sample::ranked_sample(vec![PNU_A.into(), PNU_B.into(), PNU_A.into()], 5)?;
    let again = sample::ranked_sample(vec![PNU_B.into(), PNU_A.into()], 1)?;
    assert_eq!((ranked.len(), &ranked[..1]), (2, &again[..]));
    Ok(())
}

/// A publish refuses a patch that holds more or less than its change set, and a pack publish
/// keeps every v2 field the object lane reads.
#[tokio::test]
async fn a_patch_must_hold_exactly_its_change_set() -> anyhow::Result<()> {
    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let mut lane = Lane::serving_objects("patch-gate", &rows).await?;
    let november = chrono::NaiveDate::from_ymd_opt(2026, 11, 9);
    lane.editions = [
        ("land_use_plan".to_owned(), november),
        // No load of it says which edition it is: it has no day.
        ("land_use_zone_code".to_owned(), None),
    ]
    .into();
    let base = lane.bake(&rows, SNAPSHOT, None).await?;
    let summaries = lane.summaries("base", &[&base])?;
    lane.publish(summaries, SNAPSHOT, None).await?;
    let reflected = lane.live().await?.section_packs.context("the packs")?;
    assert_eq!(
        serde_json::to_value(&reflected.reflected_editions)?,
        serde_json::json!({"land_use_plan": "2026-11-09"})
    );
    lane.editions.insert(
        "land_use_plan".to_owned(),
        chrono::NaiveDate::from_ymd_opt(2026, 12, 9),
    );
    // The patch holds A, but the change set also deletes B: B's tombstone is missing. Nothing of the
    // live manifest moves, its days included.
    let patch = lane
        .bake(&[changed_row()?], NEXT_SNAPSHOT, Some((1, &[PNU_A], &[])))
        .await?;
    let change_set = write_change_set(
        &lane.work,
        (SNAPSHOT, NEXT_SNAPSHOT),
        (0, 1, 1),
        &[PNU_A],
        &[PNU_B],
    )?;
    let before = lane.store.read_manifest().await?.0;
    assert!(lane
        .publish(
            lane.summaries("patch", &[&patch])?,
            NEXT_SNAPSHOT,
            Some(change_set)
        )
        .await
        .is_err());
    assert_eq!(lane.store.read_manifest().await?.0, before);
    Ok(())
}

/// A new generation of the lane's section, baked at the reflected snapshot, is served once
/// published; after it, a daily patch goes under the generation the section is served from, and
/// an empty change set only moves the reflected snapshot.
#[tokio::test]
async fn a_new_generation_is_served_and_patches_follow_it() -> anyhow::Result<()> {
    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let lane = Lane::serving_objects("rebake", &rows).await?;
    lane.cut_over(&rows).await?;
    let documents = vec![sections::DOCUMENTS.to_owned()];
    let rebaked = lane
        .bake_sections(&rows, SNAPSHOT, None, &documents, 2)
        .await?;
    assert_eq!((rebaked.equality.compared, rebaked.equality.equal), (2, 2));
    assert_eq!(lane.pack_keys(sections::DOCUMENTS, 2, None).len(), 1);
    let state = lane
        .publish(lane.summaries("rebake", &[&rebaked])?, SNAPSHOT, None)
        .await?;
    let generations = state
        .sections
        .iter()
        .map(|section| (section.name.as_str(), section.generation))
        .collect::<Vec<_>>();
    assert_eq!(generations, vec![(sections::DOCUMENTS, 2)]);
    assert_eq!(
        joined(lane.answer(PNU_A).await?)?,
        object(&rows[0], SNAPSHOT)?
    );

    // The daily patch: every section under the generation it is served from.
    let changed = changed_row()?;
    let patch = lane
        .bake(
            std::slice::from_ref(&changed),
            NEXT_SNAPSHOT,
            Some((1, &[PNU_A], &[PNU_B])),
        )
        .await?;
    assert_eq!(patch.generation_of(sections::DOCUMENTS), 2);
    assert_eq!(lane.pack_keys(sections::DOCUMENTS, 2, Some(1)).len(), 1);
    assert!(lane.pack_keys(sections::DOCUMENTS, 1, Some(1)).is_empty());
    let change_set = write_change_set(
        &lane.work,
        (SNAPSHOT, NEXT_SNAPSHOT),
        (0, 1, 1),
        &[PNU_A],
        &[PNU_B],
    )?;
    lane.publish_with(
        Some(lane.summaries("patch", &[&patch])?),
        NEXT_SNAPSHOT,
        1,
        Some(change_set),
    )
    .await?;
    assert_eq!(
        joined(lane.answer(PNU_A).await?)?,
        object(&changed, NEXT_SNAPSHOT)?
    );
    assert!(matches!(lane.answer(PNU_B).await?, Resolved::Tombstone));

    // An empty change set: no summaries, only the reflected snapshot moves.
    let before = lane.live().await?.section_packs.context("packs")?;
    let empty = write_change_set(
        &lane.work,
        (NEXT_SNAPSHOT, LATER_SNAPSHOT),
        (0, 0, 0),
        &[],
        &[],
    )?;
    let reflected = lane
        .publish_with(None, LATER_SNAPSHOT, 1, Some(empty))
        .await?;
    assert_eq!(reflected.reflected_gold_iceberg_snapshot_id, LATER_SNAPSHOT);
    assert_eq!(
        (reflected.sections.clone(), reflected.patches.clone()),
        (before.sections, before.patches)
    );
    let busy = write_change_set(
        &lane.work,
        (LATER_SNAPSHOT, "999990000000000004"),
        (0, 1, 0),
        &[PNU_A],
        &[],
    )?;
    assert!(
        lane.publish_with(None, "999990000000000004", 1, Some(busy))
            .await
            .is_err(),
        "a change set with changes was reflected without a patch"
    );
    Ok(())
}

/// Mounts each row's object document on a stand-in live hostname, `drift` applied to its body.
async fn live_answering(
    rows: &[JsonMap<String, JsonValue>],
    status: u16,
    drift: impl Fn(String) -> String,
) -> anyhow::Result<MockServer> {
    let prefix = &LANE.policy()?.request_path.prefix;
    let server = MockServer::start().await;
    for row in rows {
        let pnu = row["pnu"].as_str().context("pnu")?;
        let body = drift(String::from_utf8(object(row, SNAPSHOT)?)?);
        Mock::given(method("GET"))
            .and(path(format!("{prefix}{pnu}")))
            .respond_with(ResponseTemplate::new(status).set_body_bytes(body.into_bytes()))
            .mount(&server)
            .await;
    }
    Ok(server)
}

/// A faithful hostname holds; a drifted document and a 503 are each named, and the 404 of a key the
/// packs hold no document for is an answer. The objects the packs replaced decide nothing.
#[tokio::test]
async fn a_live_hostname_is_held_to_the_packs_it_serves() -> anyhow::Result<()> {
    let rows = vec![spark_row()?, empty_row(PNU_B)];
    let keys = vec![key_of(PNU_A), key_of(PNU_B)];
    let lane = Lane::serving_objects("live", &rows).await?;
    lane.cut_over(&rows).await?;
    std::fs::write(
        lane.root.join(by_pnu::object_key(LANE, 1, PNU_A)?),
        b"{\"stale\":true}\n",
    )?;

    let faithful = live_answering(&rows, 200, |body| body).await?;
    let absent = [keys.clone(), vec![key_of(PNU_C)]].concat();
    let held = live::hold(&lane.store, &faithful.uri(), &absent).await?;
    assert_eq!(held.answered, 2, "{held:?}");
    assert!(
        held.drifted.is_empty() && held.failures.is_empty(),
        "{held:?}"
    );

    let drifted = live_answering(&rows, 200, |body| body.replace("101호", "999호")).await?;
    let held = live::hold(&lane.store, &drifted.uri(), &keys).await?;
    assert_eq!(held.drifted, vec![keys[0].clone()]);

    let failing = live_answering(&rows, 503, |body| body).await?;
    let held = live::hold(&lane.store, &failing.uri(), &keys).await?;
    assert_eq!((held.answered, held.failures.len()), (0, 2), "{held:?}");
    Ok(())
}

mod bake_runs;
mod document_schema_record;
mod rollback;
mod round_trip;
mod takeover;
