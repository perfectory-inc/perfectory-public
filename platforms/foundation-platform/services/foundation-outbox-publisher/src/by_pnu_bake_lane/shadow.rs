//! The shadow read store of root ADR-0651: after a run, the documents the lane serves for one 시도
//! are brought up to its served manifest in a `DynamoDB` table, so the read path there can be
//! measured on the same keys as the packs.
//!
//! The lane's environment turns it on (`<prefix>_SHADOW_TABLE` and `<prefix>_SHADOW_SIDO`, both or
//! neither; config/aws-platform.contract.json, which infra/aws/by-pnu-shadow.tf reads to make the
//! table and grant the lane's role). What the table holds is the served packs' own gzip members,
//! so the two paths answer the same bytes by construction; the table is a projection of the packs,
//! rebuilt from them, never a source.
//!
//! What a run writes is what the manifest moved since the last projection, recorded in the table's
//! own marker item: a section whose base generation changed is written whole from its base packs
//! and every patch after it; otherwise only the patches not yet projected, in order, so a later
//! patch overwrites an earlier one and a tombstone deletes. A paged document (root ADR-0325) or one
//! past the item size keeps only its marker attributes and the reader answers that it is not here.
//! A failure is reported and leaves the lane's run as it was: the shadow never fails the bake.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{ensure, Context};
use aws_sdk_dynamodb::{
    primitives::Blob,
    types::{AttributeValue, DeleteRequest, PutRequest, WriteRequest},
    Client,
};
use foundation_publisher_by_pnu::{
    by_pnu_pack::{EntryState, Pack},
    by_pnu_serving_manifest::ServedManifest,
    by_pnu_serving_store::ByPnuServingStore,
};
use foundation_publisher_core::{
    by_pnu_gateway_contract::ByPnuLane, industrial_complex_gold_profile_store::ProfileStoreConfig,
};
use foundation_shared_kernel::settings;
use futures_util::{stream, TryStreamExt as _};
use serde::{Deserialize, Serialize};

use super::PREFIX;

/// `BatchWriteItem` takes at most 25 requests
/// (https://docs.aws.amazon.com/amazondynamodb/latest/APIReference/API_BatchWriteItem.html).
const BATCH: usize = 25;
/// Batches in flight at once: on-demand tables take a new table's 4,000 writes a second
/// (https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/on-demand-capacity-mode.html).
const IN_FLIGHT: usize = 16;
/// An item is at most 400 KB, names and values together; a member past this keeps only its marker.
const MAX_MEMBER_BYTES: usize = 380_000;
const ATTEMPTS: u32 = 8;
/// The key of the item that records what was projected, one per lane (no PNU starts with `#`).
const MARKER: &str = "#projected";

/// Where the lane's shadow goes.
pub(super) struct Shadow {
    table: String,
    sido: String,
}

/// What one section of the table reflects: its base generation and the patches written over it.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
struct Reflected {
    generation: u64,
    patches: Vec<u64>,
}

/// One pack's place in the order of writes.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Step {
    section: String,
    generation: u64,
    patch: Option<u64>,
}

#[derive(Debug, Default)]
struct Tally {
    packs: u64,
    documents: u64,
    deleted: u64,
    paged: u64,
    oversize: u64,
    member_bytes: u64,
}

impl Shadow {
    /// The lane's shadow when its environment names one.
    ///
    /// # Errors
    /// Refuses one of the two settings without the other and a 시도 that is not two digits.
    pub(super) fn from_env() -> anyhow::Result<Option<Self>> {
        let table = settings::one(&format!("{PREFIX}_SHADOW_TABLE"))?;
        let sido = settings::one(&format!("{PREFIX}_SHADOW_SIDO"))?;
        match (table, sido) {
            (None, None) => Ok(None),
            (Some(table), Some(sido)) => {
                ensure!(
                    sido.len() == 2 && sido.bytes().all(|b| b.is_ascii_digit()),
                    "{PREFIX}_SHADOW_SIDO is a two-digit 시도 code, not {sido}"
                );
                Ok(Some(Self { table, sido }))
            }
            _ => anyhow::bail!("{PREFIX}_SHADOW_TABLE and {PREFIX}_SHADOW_SIDO come together"),
        }
    }

    /// Brings the table up to the lane's served manifest for this 시도, and says what it wrote.
    ///
    /// # Errors
    /// The manifest, a pack or the table cannot be read or written.
    pub(super) async fn project(&self, lane: ByPnuLane) -> anyhow::Result<String> {
        let store = ByPnuServingStore::open(lane, &ProfileStoreConfig::R2)?;
        let (bytes, _) = store.read_manifest().await?;
        let manifest = ServedManifest::parse(lane, &bytes)?;
        let packs = manifest
            .section_packs
            .context("the lane serves no section packs")?;
        let config = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
        let client = Client::new(&config);
        let before = self.reflected(&client, lane).await?;
        let mut after = BTreeMap::new();
        let mut steps = Vec::new();
        for section in &packs.sections {
            // The manifest lists patches newest first; they are written oldest first.
            let mut patches = packs
                .patches_of(section)
                .filter(|patch| patch.units.iter().any(|unit| unit.starts_with(&self.sido)))
                .map(|patch| patch.patch)
                .collect::<Vec<_>>();
            patches.sort_unstable();
            let earlier = before.get(&section.name);
            let rebuilt = earlier.is_none_or(|earlier| earlier.generation != section.generation);
            if rebuilt {
                steps.push(Step {
                    section: section.name.clone(),
                    generation: section.generation,
                    patch: None,
                });
            }
            for &patch in &patches {
                if rebuilt || !earlier.is_some_and(|earlier| earlier.patches.contains(&patch)) {
                    steps.push(Step {
                        section: section.name.clone(),
                        generation: section.generation,
                        patch: Some(patch),
                    });
                }
            }
            after.insert(
                section.name.clone(),
                Reflected {
                    generation: section.generation,
                    patches,
                },
            );
        }
        let mut tally = Tally::default();
        for step in &steps {
            let keys = store
                .list_pack_keys(&step.section, step.generation, step.patch)
                .await?
                .into_iter()
                .filter(|key| self.holds(lane, key))
                .collect::<Vec<_>>();
            for key in keys {
                let pack = Pack::read(&store.read_bytes(&key).await?)
                    .with_context(|| format!("pack {key} does not read"))?;
                let requests = self.requests(lane, step, &pack, &mut tally)?;
                tally.packs += 1;
                self.write(&client, &requests).await?;
            }
        }
        if steps.is_empty() && before == after {
            return Ok(format!(
                "table {} already reflects the served manifest",
                self.table
            ));
        }
        self.record(&client, lane, &after).await?;
        Ok(format!(
            "table {}: {} steps, {} packs, {} documents ({} member bytes), {} deleted, {} paged and {} oversize kept as markers",
            self.table,
            steps.len(),
            tally.packs,
            tally.documents,
            tally.member_bytes,
            tally.deleted,
            tally.paged,
            tally.oversize
        ))
    }

    /// Whether a listed pack key is a pack of a legal dong of this 시도.
    fn holds(&self, lane: ByPnuLane, key: &str) -> bool {
        foundation_publisher_core::r2_layout::by_pnu_packs::parse_pack_key(lane, key)
            .is_some_and(|parsed| parsed.unit.starts_with(&self.sido))
    }

    fn requests(
        &self,
        lane: ByPnuLane,
        step: &Step,
        pack: &Pack,
        tally: &mut Tally,
    ) -> anyhow::Result<Vec<WriteRequest>> {
        let mut requests = Vec::with_capacity(pack.entries.len());
        for entry in &pack.entries {
            let pnu = AttributeValue::S(entry.pnu.clone());
            let lane_name = AttributeValue::S(lane.name().to_owned());
            if entry.state == EntryState::Tombstone {
                tally.deleted += 1;
                let delete = DeleteRequest::builder()
                    .key("pnu", pnu)
                    .key("lane", lane_name)
                    .build()?;
                requests.push(WriteRequest::builder().delete_request(delete).build());
                continue;
            }
            let member = pack
                .member(entry)?
                .context("a document entry has no member")?;
            let mut put = PutRequest::builder()
                .item("pnu", pnu)
                .item("lane", lane_name)
                .item("generation", AttributeValue::N(step.generation.to_string()))
                .item(
                    "patch",
                    AttributeValue::N(step.patch.unwrap_or(0).to_string()),
                );
            let pages = pack.page_count(entry);
            if pages > 1 {
                tally.paged += 1;
                put = put.item("pages", AttributeValue::N(pages.to_string()));
            } else if member.len() > MAX_MEMBER_BYTES {
                tally.oversize += 1;
                put = put.item("oversize", AttributeValue::N(member.len().to_string()));
            } else {
                tally.documents += 1;
                tally.member_bytes += u64::try_from(member.len())?;
                put = put.item("doc", AttributeValue::B(Blob::new(member)));
            }
            requests.push(WriteRequest::builder().put_request(put.build()?).build());
        }
        Ok(requests)
    }

    /// Every request, in batches, the unprocessed ones again with a growing pause.
    async fn write(&self, client: &Client, requests: &[WriteRequest]) -> anyhow::Result<()> {
        let batches = requests
            .chunks(BATCH)
            .map(<[WriteRequest]>::to_vec)
            .collect::<Vec<_>>();
        stream::iter(batches.into_iter().map(Ok::<_, anyhow::Error>))
            .try_for_each_concurrent(IN_FLIGHT, |batch| self.write_batch(client, batch))
            .await
    }

    async fn write_batch(
        &self,
        client: &Client,
        mut batch: Vec<WriteRequest>,
    ) -> anyhow::Result<()> {
        for attempt in 0..ATTEMPTS {
            let answer = client
                .batch_write_item()
                .request_items(&self.table, batch)
                .send()
                .await
                .with_context(|| format!("BatchWriteItem on {}", self.table))?;
            batch = answer
                .unprocessed_items
                .and_then(|mut left| left.remove(&self.table))
                .unwrap_or_default();
            if batch.is_empty() {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(50 << attempt)).await;
        }
        anyhow::bail!(
            "{} writes stayed unprocessed after {ATTEMPTS} attempts",
            batch.len()
        )
    }

    async fn reflected(
        &self,
        client: &Client,
        lane: ByPnuLane,
    ) -> anyhow::Result<BTreeMap<String, Reflected>> {
        let answer = client
            .get_item()
            .table_name(&self.table)
            .key("pnu", AttributeValue::S(MARKER.to_owned()))
            .key("lane", AttributeValue::S(lane.name().to_owned()))
            .consistent_read(true)
            .send()
            .await
            .with_context(|| format!("GetItem of the marker on {}", self.table))?;
        let Some(state) = answer.item.as_ref().and_then(|item| item.get("state")) else {
            return Ok(BTreeMap::new());
        };
        let text = state
            .as_s()
            .map_err(|_| anyhow::anyhow!("the marker's state is not a string"))?;
        serde_json::from_str(text).context("the marker's state does not parse")
    }

    async fn record(
        &self,
        client: &Client,
        lane: ByPnuLane,
        after: &BTreeMap<String, Reflected>,
    ) -> anyhow::Result<()> {
        client
            .put_item()
            .table_name(&self.table)
            .item("pnu", AttributeValue::S(MARKER.to_owned()))
            .item("lane", AttributeValue::S(lane.name().to_owned()))
            .item("state", AttributeValue::S(serde_json::to_string(after)?))
            .send()
            .await
            .with_context(|| format!("PutItem of the marker on {}", self.table))?;
        Ok(())
    }
}
