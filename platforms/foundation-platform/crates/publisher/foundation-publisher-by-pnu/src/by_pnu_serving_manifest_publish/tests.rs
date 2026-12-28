//! The manifest's shared write and the rollback that goes through it: a lost race, a lost answer, the
//! pins, and what a rollback may drop. PNUs and snapshot ids sit in the repository-reserved synthetic
//! namespaces (`tools/semgrep/rules/public-repository-safety.yml`). The pack lanes' rollbacks are in
//! `section_packs/tests/rollback.rs`.

use std::path::{Path, PathBuf};

use anyhow::Context as _;

use super::{
    commit, document_schema_version, gold_table, keep_before_change, read_existing,
    require_gateway_reads_packs, roll_back, RollbackConfig,
};
use crate::by_pnu_gateway_contract::{by_pnu_serving_patch_policy, section_pack_policy, ByPnuLane};
use crate::by_pnu_serving_manifest::{PatchEntry, ServedManifest, ServingManifest};
use crate::by_pnu_serving_store::ByPnuServingStore;
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;
use crate::r2_layout::by_pnu;

const PNU_A: &str = "9999900000100000000";
const BASE_SNAPSHOT: &str = "999990000000000001";
const NEXT_SNAPSHOT: &str = "999990000000000002";
const LATER_SNAPSHOT: &str = "999990000000000003";
const LANES: [ByPnuLane; 2] = [ByPnuLane::Parcel, ByPnuLane::Building];
/// What another publish leaves in place of the manifest in the race tests.
const RACED_MANIFEST: &[u8] = b"{\"moved_by\":\"another publish\"}\n";

struct Fixture {
    lane: ByPnuLane,
    root: PathBuf,
    store: ByPnuServingStore,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    /// A lane whose live manifest serves patches 2 and 1 over base generation 3, and whose history
    /// holds the two states before: the base alone, and the base with patch 1.
    async fn two_patches(lane: ByPnuLane, label: &str) -> anyhow::Result<Self> {
        let root = std::env::temp_dir().join(format!(
            "foundation-platform-by-pnu-rollback-{label}-{}",
            uuid::Uuid::now_v7()
        ));
        std::fs::create_dir_all(&root)?;
        let store =
            ByPnuServingStore::open(lane, &ProfileStoreConfig::Local { root: root.clone() })?;
        let fx = Self { lane, root, store };
        for (count, reflected) in [BASE_SNAPSHOT, NEXT_SNAPSHOT, LATER_SNAPSHOT]
            .into_iter()
            .enumerate()
        {
            let body = fx.manifest(count, reflected)?.to_bytes()?;
            let live = if count == 0 {
                None
            } else {
                Some(read_existing(&fx.store).await?)
            };
            commit(&fx.store, live.as_ref(), &body).await?;
        }
        Ok(fx)
    }

    /// The manifest of base generation 3 with its first `patches` patches.
    fn manifest(&self, patches: usize, reflected: &str) -> anyhow::Result<ServingManifest> {
        let policy = by_pnu_serving_patch_policy()?;
        let entries = [(1, NEXT_SNAPSHOT), (2, LATER_SNAPSHOT)]
            .into_iter()
            .take(patches)
            .map(|(generation, snapshot)| PatchEntry {
                generation,
                gold_iceberg_snapshot_id: snapshot.to_owned(),
                upserted: 1,
                deleted: 0,
                prefixes: vec![PNU_A[..policy.pnu_prefix_length].to_owned()],
            })
            .rev()
            .collect();
        Ok(ServingManifest {
            schema_version: policy.manifest_schema_version,
            unit: self.lane.unit().to_owned(),
            base_generation: 3,
            base_object_count: 100,
            document_schema_version: document_schema_version(self.lane).to_owned(),
            gold_table: gold_table(self.lane).to_string(),
            gold_iceberg_snapshot_id: BASE_SNAPSHOT.to_owned(),
            reflected_gold_iceberg_snapshot_id: reflected.to_owned(),
            pnu_prefix_length: policy.pnu_prefix_length,
            patches: entries,
            object_count: 100,
            published_at_utc: format!("2026-01-0{}T00:00:00Z", patches + 1),
            verified_rebase: None,
            reflected_gold_snapshot_tag: None,
            section_packs: None,
            hold: None,
        })
    }

    fn config(&self, target: String) -> RollbackConfig {
        RollbackConfig {
            output: ProfileStoreConfig::Local {
                root: self.root.clone(),
            },
            target,
            reason: "a bad publish".to_owned(),
            dry_run: false,
            // No packs, so nobody is asked.
            gateway_base_url: String::new(),
        }
    }

    fn manifest_path(&self) -> anyhow::Result<PathBuf> {
        Ok(self.root.join(by_pnu::manifest_key(self.lane)?))
    }

    async fn live(&self) -> anyhow::Result<ServedManifest> {
        ServedManifest::parse(self.lane, &self.store.read_manifest().await?.0)
    }

    /// The history key of the state with `patches` patches.
    async fn history(&self, patches: usize) -> anyhow::Result<String> {
        for key in self
            .store
            .list_all(&by_pnu::manifest_history_prefix(self.lane)?)
            .await?
        {
            let recorded = ServedManifest::parse(self.lane, &self.store.read_bytes(&key).await?)?;
            if recorded.patches.len() == patches {
                return Ok(key);
            }
        }
        anyhow::bail!("no state of {patches} patches is in the history")
    }

    /// The snapshots this lane's pins name, sorted.
    fn pinned(&self) -> anyhow::Result<Vec<String>> {
        let mut snapshots = read_tags(&self.root)?
            .get(gold_table(self.lane).as_str())
            .into_iter()
            .flatten()
            .filter(|(name, _)| {
                name.starts_with(&crate::by_pnu_serving_pins::tag_prefix(self.lane))
            })
            .map(|(_, snapshot)| snapshot.to_string())
            .collect::<Vec<_>>();
        snapshots.sort();
        Ok(snapshots)
    }
}

type Tags = std::collections::BTreeMap<String, std::collections::BTreeMap<String, i64>>;

fn read_tags(root: &Path) -> anyhow::Result<Tags> {
    match std::fs::read(root.join(crate::by_pnu_serving_pins::LOCAL_TAGS_FILE)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Tags::new()),
        Err(error) => Err(error.into()),
    }
}

/// Pins `snapshot` for `lane` at `published`, as another publish would.
fn plant_pin(root: &Path, lane: ByPnuLane, published: &str, snapshot: &str) -> anyhow::Result<()> {
    let snapshot = snapshot.parse::<i64>()?;
    let name =
        crate::by_pnu_serving_pins::tag_name(lane, published, snapshot, uuid::Uuid::now_v7())?;
    let mut tags = read_tags(root)?;
    tags.entry(gold_table(lane).to_string())
        .or_default()
        .insert(name, snapshot);
    std::fs::write(
        root.join(crate::by_pnu_serving_pins::LOCAL_TAGS_FILE),
        serde_json::to_vec(&tags)?,
    )?;
    Ok(())
}

/// The Worker reads one pack format and one document major: a publish in another keeps the state
/// before it, and a later publish of the same leaves it. 2026-12-19: the 실거래 documents' new major
/// reached the Worker before the lane, and nothing kept was asked for a document major.
#[tokio::test]
async fn a_publish_in_another_format_or_document_schema_keeps_the_state_before_it(
) -> anyhow::Result<()> {
    let fx = Fixture::two_patches(ByPnuLane::Parcel, "format").await?;
    let policy = section_pack_policy()?;
    let format = policy.format_version;
    let schema = document_schema_version(fx.lane);
    let state = |format_version: u16, schema: &str, reflected: &str| -> anyhow::Result<Vec<u8>> {
        let mut manifest = fx.manifest(2, reflected)?;
        manifest.section_packs = Some(serde_json::from_value(serde_json::json!({
            "schema_version": policy.manifest_section_packs_schema_version,
            "format_version": format_version,
            "unit_prefix_length": policy.unit_prefix_length,
            "document_schema_version": schema,
            "gold_table": gold_table(fx.lane).to_string(),
            "reflected_gold_iceberg_snapshot_id": reflected,
            "document_count": 100,
            "sections": [{
                "name": "documents",
                "generation": 1,
                "gold_iceberg_snapshot_id": BASE_SNAPSHOT,
                "document_count": 100,
                "pack_count": 1,
                "patch_floor": 0,
            }],
            "patches": [],
        }))?);
        // Not `to_bytes`: it writes the contract's own format and sections only.
        Ok(serde_json::to_vec(&manifest)?)
    };
    let kept = by_pnu::manifest_before_change_key(fx.lane, by_pnu::manifest_key(fx.lane)?)?;
    let (other_format, other_schema) = (
        state(format + 1, schema, NEXT_SNAPSHOT)?,
        state(
            format,
            "foundation-platform.example_by_pnu.v9",
            NEXT_SNAPSHOT,
        )?,
    );
    // Each published body, and the state kept once it is live.
    for (body, expected) in [
        (other_format.clone(), None),
        (state(format, schema, LATER_SNAPSHOT)?, Some(&other_format)),
        (state(format, schema, NEXT_SNAPSHOT)?, Some(&other_format)),
        (
            other_schema.clone(),
            Some(&state(format, schema, NEXT_SNAPSHOT)?),
        ),
        (state(format, schema, LATER_SNAPSHOT)?, Some(&other_schema)),
    ] {
        let live = read_existing(&fx.store).await?;
        keep_before_change(&fx.store, &live, &body).await?;
        commit(&fx.store, Some(&live), &body).await?;
        match expected {
            None => assert!(!fx.store.exists(&kept).await?),
            Some(before) => assert_eq!(&fx.store.read_bytes(&kept).await?, before),
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_rollback_drops_the_newest_patches_and_nothing_else() -> anyhow::Result<()> {
    for lane in LANES {
        let fx = Fixture::two_patches(lane, "drops").await?;
        let before = fx.live().await?;
        let rolled = roll_back(&fx.config(fx.history(1).await?), &fx.store).await?;
        assert_eq!(rolled.patches, before.patches[1..]);
        assert_eq!(rolled.reflected_gold_iceberg_snapshot_id, NEXT_SNAPSHOT);
        assert_eq!(rolled.base_generation, before.base_generation);
        assert_eq!(fx.live().await?.patches, rolled.patches);
        // The manifest it replaced is in the history, and is not a state behind the live one.
        let refused = roll_back(&fx.config(fx.history(2).await?), &fx.store).await;
        assert!(refused.is_err(), "a rollback added a patch");
        let object = by_pnu::object_key(lane, 3, PNU_A)?;
        let refused = roll_back(&fx.config(object), &fx.store).await;
        assert!(
            refused.is_err(),
            "a rollback took a key outside the history"
        );
        assert_eq!(fx.live().await?.patches, rolled.patches);
    }
    Ok(())
}

/// The line a person reads before a rollback: what is served, in one short line however many units
/// the patches list.
#[test]
fn a_served_state_names_the_generations_and_the_newest_patch() -> anyhow::Result<()> {
    let manifest = serde_json::json!({
        "published_at_utc": "2026-01-02T00:00:00Z",
        "section_packs": {
            "format_version": 1,
            "sections": [{"name": "documents", "generation": 2}, {"name": "places", "generation": 1}],
            "patches": [{"patch": 7, "units": ["1", "2"]}, {"patch": 5, "units": ["1"]}],
            "document_count": 100,
            "reflected_gold_iceberg_snapshot_id": NEXT_SNAPSHOT,
        },
    });
    assert_eq!(
        super::served_state(&serde_json::to_vec(&manifest)?)?,
        serde_json::json!({
            "published_at_utc": "2026-01-02T00:00:00Z",
            "generations": {"documents": 2, "places": 1},
            "pack_format": 1,
            "patches": 2,
            "newest_patch": 7,
            "documents": 100,
            "gold_snapshot": NEXT_SNAPSHOT,
            "hold": null,
        })
    );
    Ok(())
}

/// The manifest is written over the version that was read: a rollback that loses the race to another
/// publish is refused, the other publish's manifest stays, and the new pin goes when the live
/// manifest does not reflect it.
#[tokio::test]
async fn a_manifest_moved_since_it_was_read_is_not_overwritten() -> anyhow::Result<()> {
    for lane in LANES {
        let fx = Fixture::two_patches(lane, "race").await?;
        let manifest = fx.manifest_path()?;
        let target = fx.history(1).await?;
        for winner in [
            RACED_MANIFEST.to_vec(),
            fx.manifest(0, BASE_SNAPSHOT)?.to_bytes()?,
        ] {
            let before = std::fs::read(&manifest)?;
            let (at, body) = (manifest.clone(), winner.clone());
            let store = fx.store.clone().with_race_before_manifest_write(move || {
                let _ = std::fs::write(&at, &body);
            });
            let error = roll_back(&fx.config(target.clone()), &store)
                .await
                .err()
                .context("a rollback that lost the race was written")?;
            assert!(
                format!("{error:#}").contains("changed while this publish ran"),
                "{error:#}"
            );
            assert_eq!(std::fs::read(&manifest)?, winner);
            std::fs::write(&manifest, before)?;
        }
        assert_eq!(
            fx.pinned()?,
            Vec::<String>::new(),
            "a lost race kept its pin"
        );
    }
    Ok(())
}

/// The rollback pins the snapshot its manifest reflects and releases the older pin once it is live.
/// A snapshot that cannot be pinned does not stop it: it is the way back from a bad publish.
#[tokio::test]
async fn a_rollback_moves_the_pin_and_goes_on_without_one() -> anyhow::Result<()> {
    for lane in LANES {
        let fx = Fixture::two_patches(lane, "pins").await?;
        plant_pin(&fx.root, lane, "2026-01-01T00:00:00Z", LATER_SNAPSHOT)?;
        roll_back(&fx.config(fx.history(1).await?), &fx.store).await?;
        assert_eq!(fx.pinned()?, vec![NEXT_SNAPSHOT]);

        std::fs::write(
            fx.root.join(crate::by_pnu_serving_pins::LOCAL_TAGS_FILE),
            b"not json",
        )?;
        let rolled = roll_back(&fx.config(fx.history(0).await?), &fx.store).await?;
        assert_eq!(rolled.reflected_gold_snapshot_tag, None);
        assert!(fx.live().await?.patches.is_empty());
    }
    Ok(())
}

/// A manifest write whose answer is lost after the store accepted it: the manifest it wrote is live,
/// so its pin stays, and the command reports what is served.
#[tokio::test]
async fn a_manifest_write_that_failed_but_landed_keeps_its_pin() -> anyhow::Result<()> {
    for lane in LANES {
        let fx = Fixture::two_patches(lane, "landed").await?;
        let store = fx.store.clone().with_failure_after_manifest_write();
        let rolled = roll_back(&fx.config(fx.history(1).await?), &store).await?;
        let live = fx.live().await?;
        assert_eq!(live.reflected_gold_iceberg_snapshot_id, NEXT_SNAPSHOT);
        assert!(live.reflected_gold_snapshot_tag.is_some());
        assert_eq!(
            live.reflected_gold_snapshot_tag,
            rolled.reflected_gold_snapshot_tag
        );
        assert_eq!(fx.pinned()?, vec![NEXT_SNAPSHOT]);
    }
    Ok(())
}

/// A publish that pins after this one and has not written its manifest yet keeps its pin: the release
/// takes only pins older than the one the live manifest names.
#[tokio::test]
async fn a_release_keeps_the_pin_of_a_publish_still_running() -> anyhow::Result<()> {
    for lane in LANES {
        let fx = Fixture::two_patches(lane, "running").await?;
        plant_pin(&fx.root, lane, "2026-01-01T00:00:00Z", BASE_SNAPSHOT)?;
        let root = fx.root.clone();
        let store = fx.store.clone().with_race_before_manifest_write(move || {
            let _ = plant_pin(&root, lane, "2099-01-01T00:00:00Z", LATER_SNAPSHOT);
        });
        roll_back(&fx.config(fx.history(1).await?), &store).await?;
        assert_eq!(fx.pinned()?, vec![NEXT_SNAPSHOT, LATER_SNAPSHOT]);
    }
    Ok(())
}

/// A lane steps back only to documents its gateway names: one that does not read them would go on
/// answering from the state before the change, so the rollback would change nothing.
#[tokio::test]
async fn packs_of_documents_the_gateway_does_not_read_are_no_way_back() -> anyhow::Result<()> {
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};

    let lane = ByPnuLane::from_unit("parcel-public-auction-by-pnu").context("the lane")?;
    let policy = section_pack_policy()?;
    let packs = serde_json::from_value(serde_json::json!({
        "schema_version": policy.manifest_section_packs_schema_version,
        "format_version": policy.format_version,
        "unit_prefix_length": policy.unit_prefix_length,
        "document_schema_version": "example.v1",
        "gold_table": gold_table(lane).to_string(),
        "reflected_gold_iceberg_snapshot_id": BASE_SNAPSHOT,
        "document_count": 1,
        "sections": [],
        "patches": [],
    }))?;
    let gateway = MockServer::start().await;
    for (reads, accepted) in [
        (
            serde_json::json!({"document_schema_versions": ["example.v1", "example.v2"]}),
            true,
        ),
        (
            serde_json::json!({"document_schema_versions": ["example.v2"]}),
            false,
        ),
        // A lane the registry does not list, and a gateway from before it named them.
        (serde_json::json!({"document_schema_versions": null}), true),
        (serde_json::json!({}), false),
    ] {
        let mut answer = serde_json::json!({
            "unit": lane.unit(),
            "manifest_schema_versions": [2],
            "pack_format_versions": [policy.format_version],
        });
        answer
            .as_object_mut()
            .context("an answer")?
            .extend(reads.as_object().cloned().unwrap_or_default());
        gateway.reset().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(&gateway)
            .await;
        let asked = require_gateway_reads_packs(lane, &gateway.uri(), &packs).await;
        assert_eq!(asked.is_ok(), accepted, "{reads}: {:?}", asked.err());
    }
    Ok(())
}
