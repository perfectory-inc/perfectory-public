//! Where by-PNU serving objects live, for every command of both lanes that touches them.
//!
//! One definition shared by the pack bake, the publish, the rollback and the state report, so the
//! store a manifest is checked against and the store the bake wrote to are the same store by
//! construction.
//!
//! The `s3` driver is the work store in the tasks' own Region, where the doors read `serving/`: an
//! upload to it leaves no AWS network. The same bucket holds every other lane's files, so a key this
//! lane would not itself have produced is refused before any write.
//!
//! Every pack, parts index and history copy of a replaced manifest is create-only. The manifest is
//! the one mutable object, and it is replaced only over the version the publish read
//! (compare-and-swap).
//!
//! The edition of the parcels in service has one manifest of the lane, and the one being built has
//! another (`Manifests`): its first publish starts from the one in service, so the packs that did
//! not change are named by both and written once.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, ensure, Context};
use foundation_outbox::{
    object_storage::{
        ConditionalWrite, ObjectWriteMode, PutObjectRequest, R2InventoryRequest, WorkStoreSettings,
        MAX_R2_INVENTORY_MAX_KEYS,
    },
    EvidenceByteReader, FileObjectStorage, ObjectStorageService, PublishError, R2ObjectStorage,
};
use foundation_publisher_core::serving_edition::{self, ServingEdition};
use foundation_shared_kernel::settings;
use tokio::sync::OnceCell;

use crate::by_pnu_gateway_contract::{section_pack_policy, ByPnuLane};
use crate::by_pnu_serving_generations;
use crate::r2_layout::{by_pnu, by_pnu_packs};

/// Which store a command was pointed at.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ServingStoreConfig {
    /// A directory of this machine, for rehearsal and tests.
    Local {
        /// Root the object keys are resolved under.
        root: PathBuf,
    },
    /// The work store ([`WorkStoreSettings`]), reached as the task's own role.
    S3,
}

impl ServingStoreConfig {
    /// The store the settings of `lane` name: `OUTPUT_STORAGE_DRIVER` is `s3`, or `local`, which is
    /// also what no driver means, over the directory `OUTPUT_ROOT`.
    ///
    /// # Errors
    /// Returns an error when the driver is neither or the local one has no root.
    pub fn from_env(lane: ByPnuLane) -> anyhow::Result<Self> {
        let driver = lane.env("OUTPUT_STORAGE_DRIVER");
        match settings::one(&driver)?.as_deref() {
            Some("s3") => Ok(Self::S3),
            None | Some("local") => Ok(Self::Local {
                root: settings::required(&lane.env("OUTPUT_ROOT"))
                    .context("the local driver requires an output root")?
                    .into(),
            }),
            Some(other) => bail!("{driver} must be local or s3, not {other}"),
        }
    }
}

/// The setting, under the lane's prefix, that names the manifest a step of the lane's bake reads and
/// writes: its run decides once which edition it bakes. A command without it is of the one in service.
pub const MANIFEST_KEY: &str = "MANIFEST_KEY";

/// Which of the lane's manifests a store is of, and the others.
#[derive(Clone, Debug)]
struct Manifests {
    /// The one this store reads and writes.
    own: String,
    /// The one the doors read. An edition's own starts from it.
    in_service: String,
    /// Those a door may read: every edition's the edition file names, and the lane's one manifest,
    /// which is read where there is no such file.
    kept: BTreeSet<String>,
}

impl Manifests {
    /// Of the manifest `own`, or without one of the one in service, by the edition file.
    fn of(
        lane: ByPnuLane,
        own: Option<String>,
        file: Option<&ServingEdition>,
    ) -> anyhow::Result<Self> {
        let always = by_pnu::manifest_key(lane)?.to_owned();
        let in_service = match file {
            Some(file) => file.in_service.documents(lane)?,
            None => always.clone(),
        };
        let own = own.unwrap_or_else(|| in_service.clone());
        ensure!(
            by_pnu::is_manifest_key(lane, &own),
            "{own} is no manifest of the {} lane",
            lane.noun()
        );
        let mut kept = BTreeSet::from([always, own.clone()]);
        for edition in file.into_iter().flat_map(ServingEdition::editions) {
            kept.insert(edition.documents(lane)?);
        }
        Ok(Self {
            own,
            in_service,
            kept,
        })
    }
}

/// An opened by-PNU serving object store of one lane.
#[derive(Clone)]
pub struct ByPnuServingStore {
    lane: ByPnuLane,
    backend: Backend,
    /// Found at the first read of a manifest: the edition file is asked once.
    manifests: Arc<OnceCell<Manifests>>,
    /// Stands in for another publish moving the manifest between this publish's read and its
    /// write (tests only).
    #[cfg(test)]
    race_before_manifest_write: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Stands in for a manifest write whose answer was lost after the store accepted it: the
    /// write lands, and the call still fails (tests only).
    #[cfg(test)]
    fail_after_manifest_write: bool,
}

/// The manifest write lost its compare-and-swap: another publish moved the manifest after this
/// one read it, and nothing was written. Every other write failure leaves it unknown whether the
/// write landed.
#[derive(Debug)]
pub struct ManifestMoved {
    key: String,
    found: &'static str,
}

impl std::fmt::Display for ManifestMoved {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "the serving manifest {} changed while this publish ran ({}); another publish moved \
             it. Nothing was written — rerun against the manifest now served",
            self.key, self.found
        )
    }
}

impl std::error::Error for ManifestMoved {}

#[derive(Clone)]
enum Backend {
    /// Objects under a local root, for rehearsal and tests. The root rides along because listing
    /// walks the directory the adapter does not expose.
    Local(FileObjectStorage, PathBuf),
    /// Objects in the work store.
    S3(Box<R2ObjectStorage>),
}

impl ByPnuServingStore {
    /// Opens the store described by `config` for `lane`.
    ///
    /// # Errors
    /// Returns an error when the local root cannot be used or the environment names no work store.
    pub async fn open(lane: ByPnuLane, config: &ServingStoreConfig) -> anyhow::Result<Self> {
        match config {
            ServingStoreConfig::Local { root } => Self::local(lane, root),
            ServingStoreConfig::S3 => {
                let storage = R2ObjectStorage::work_store(&WorkStoreSettings::from_env()?).await?;
                Ok(Self::over(lane, Backend::S3(Box::new(storage))))
            }
        }
    }

    /// The store of `lane` under the directory `root`.
    ///
    /// # Errors
    /// Returns an error when the root cannot be used.
    pub(crate) fn local(lane: ByPnuLane, root: &Path) -> anyhow::Result<Self> {
        let storage = FileObjectStorage::new(root).with_context(|| {
            format!("failed to configure local serving root {}", root.display())
        })?;
        Ok(Self::over(lane, Backend::Local(storage, root.to_owned())))
    }

    fn over(lane: ByPnuLane, backend: Backend) -> Self {
        Self {
            lane,
            backend,
            manifests: Arc::default(),
            #[cfg(test)]
            race_before_manifest_write: None,
            #[cfg(test)]
            fail_after_manifest_write: false,
        }
    }

    /// Makes every manifest write land and then fail, as a lost answer would (tests only).
    #[cfg(test)]
    pub fn with_failure_after_manifest_write(mut self) -> Self {
        self.fail_after_manifest_write = true;
        self
    }

    /// Runs `race` right before every manifest write, as another writer would (tests only).
    #[cfg(test)]
    pub fn with_race_before_manifest_write(
        mut self,
        race: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        self.race_before_manifest_write = Some(Arc::new(race));
        self
    }

    /// The store of the manifest `own` under the edition file `file` (tests only).
    #[cfg(test)]
    pub fn of_edition(mut self, own: &str, file: &ServingEdition) -> anyhow::Result<Self> {
        let manifests = Manifests::of(self.lane, Some(own.to_owned()), Some(file))?;
        self.manifests = Arc::new(OnceCell::new_with(Some(manifests)));
        Ok(self)
    }

    pub const fn lane(&self) -> ByPnuLane {
        self.lane
    }

    async fn manifests(&self) -> anyhow::Result<&Manifests> {
        self.manifests
            .get_or_try_init(|| async {
                match &self.backend {
                    Backend::Local(..) => Manifests::of(self.lane, None, None),
                    Backend::S3(..) => Manifests::of(
                        self.lane,
                        settings::one(&self.lane.env(MANIFEST_KEY))?,
                        serving_edition::read().await?.as_ref(),
                    ),
                }
            })
            .await
    }

    /// The key of the manifest this store reads and writes.
    ///
    /// # Errors
    /// Returns an error when the edition file does not answer or names no manifest of the lane.
    pub async fn manifest(&self) -> anyhow::Result<&str> {
        Ok(&self.manifests().await?.own)
    }

    /// Whether the doors read this store's manifest.
    ///
    /// # Errors
    /// As [`Self::manifest`].
    pub async fn is_in_service(&self) -> anyhow::Result<bool> {
        let manifests = self.manifests().await?;
        Ok(manifests.own == manifests.in_service)
    }

    /// Every manifest of the lane a door may read, this store's own with them: what stands in none of
    /// them nobody reads.
    ///
    /// # Errors
    /// As [`Self::manifest`].
    pub async fn kept_manifests(&self) -> anyhow::Result<&BTreeSet<String>> {
        Ok(&self.manifests().await?.kept)
    }

    /// Whether the lane has a manifest to read: this store's own, or the one it starts from.
    ///
    /// # Errors
    /// As [`Self::manifest`], and when the provider rejects the question.
    pub async fn has_manifest(&self) -> anyhow::Result<bool> {
        let manifests = self.manifests().await?;
        Ok(self.exists(&manifests.own).await? || self.exists(&manifests.in_service).await?)
    }

    /// Every patch generation of base `generation` that holds at least one object, published or
    /// not: a new patch is numbered above all of them, so a half-written or rolled-back patch
    /// directory is never reused.
    ///
    /// # Errors
    /// Returns an error when the listing fails or is cut short.
    pub async fn list_patches_with_objects(
        &self,
        generation: u64,
    ) -> anyhow::Result<BTreeSet<u64>> {
        let prefix = by_pnu::patch_directories_prefix(self.lane, generation)?;
        match &self.backend {
            Backend::Local(_, root) => {
                let base = by_pnu::generation_prefix(self.lane, generation)?;
                let mut patches = BTreeSet::new();
                for (name, is_dir) in read_directory(&root.join(&base))? {
                    let candidate = format!("{base}{name}/");
                    if is_dir && !read_directory(&root.join(&candidate))?.is_empty() {
                        if let Some(patch) =
                            by_pnu::patch_of_prefix(self.lane, generation, &candidate)
                        {
                            patches.insert(patch);
                        }
                    }
                }
                Ok(patches)
            }
            Backend::S3(storage) => {
                let request =
                    R2InventoryRequest::new(Some(&prefix), Some(MAX_R2_INVENTORY_MAX_KEYS))
                        .context("failed to build the patch directory listing request")?;
                let page = storage
                    .inventory(request)
                    .await
                    .with_context(|| format!("failed to list the patch directories {prefix}"))?;
                ensure!(
                    !page.is_truncated(),
                    "the listing of {prefix} was cut short; which patches hold objects is unknown"
                );
                Ok(page
                    .common_prefixes()
                    .iter()
                    .filter_map(|common| by_pnu::patch_of_prefix(self.lane, generation, common))
                    .collect())
            }
        }
    }

    /// Every generation that holds at least one object, published or not (see
    /// `by_pnu_serving_generations`). Read-only.
    ///
    /// # Errors
    /// Returns an error when the listing fails or is cut short.
    pub async fn list_generations_with_objects(&self) -> anyhow::Result<BTreeSet<u64>> {
        let lane = self.lane;
        match &self.backend {
            Backend::Local(_, root) => by_pnu_serving_generations::in_directory(root, lane),
            Backend::S3(storage) => by_pnu_serving_generations::in_bucket(storage, lane).await,
        }
    }

    async fn list_directory(&self, directory: &str) -> anyhow::Result<Vec<String>> {
        match &self.backend {
            Backend::Local(_, root) => Ok(read_directory(&root.join(directory))?
                .into_iter()
                .filter(|(_, is_dir)| !is_dir)
                .map(|(name, _)| format!("{directory}{name}"))
                .collect()),
            Backend::S3(storage) => {
                let request =
                    R2InventoryRequest::new(Some(directory), Some(MAX_R2_INVENTORY_MAX_KEYS))
                        .context("failed to build the serving list request")?;
                let report = storage
                    .inventory_audit(request)
                    .await
                    .with_context(|| format!("failed to list serving objects under {directory}"))?;
                Ok(report
                    .objects()
                    .iter()
                    .map(|object| object.key.clone())
                    .collect())
            }
        }
    }

    /// Writes one section pack create-only, reusing an existing pack only when
    /// the bytes match. Returns whether the pack was newly created.
    ///
    /// # Errors
    /// Returns an error when the key is not a canonical pack key of the lane, the provider rejects
    /// the write, or the key already holds different bytes.
    pub async fn write_pack_create_only(
        &self,
        key: &str,
        body: &[u8],
        sha256: &str,
    ) -> anyhow::Result<bool> {
        ensure!(
            by_pnu_packs::parse_pack_key(self.lane, key).is_some(),
            "refusing to write {key} : it is not a canonical {} section pack key",
            self.lane.noun()
        );
        let policy = section_pack_policy()?;
        self.create_only(
            key,
            body,
            sha256,
            &policy.content_type,
            &policy.cache_control,
        )
        .await
    }

    /// Writes one section generation's parts index create-only, reusing an
    /// existing index only when the bytes match. Returns whether it was newly created.
    ///
    /// # Errors
    /// Returns an error when the key is not that index's key, the provider rejects the write, or
    /// the key already holds different bytes.
    pub async fn write_parts_index_create_only(
        &self,
        section: &str,
        generation: u64,
        body: &[u8],
        sha256: &str,
    ) -> anyhow::Result<(String, bool)> {
        let key = by_pnu_packs::parts_index_key(self.lane, section, generation)?;
        let policy = section_pack_policy()?;
        let created = self
            .create_only(
                &key,
                body,
                sha256,
                "application/json",
                &policy.cache_control,
            )
            .await?;
        Ok((key, created))
    }

    /// Every pack key of one section's base generation (`patch` `None`) or of one patch of it.
    ///
    /// # Errors
    /// Returns an error when the numbers violate the grammar or the listing fails.
    pub async fn list_pack_keys(
        &self,
        section: &str,
        generation: u64,
        patch: Option<u64>,
    ) -> anyhow::Result<BTreeSet<String>> {
        let directory = by_pnu_packs::directory(self.lane, section, generation, patch)?;
        let keys = self.list_directory(&directory).await?;
        Ok(keys
            .into_iter()
            .filter(|key| {
                by_pnu_packs::parse_pack_key(self.lane, key).is_some_and(|parsed| {
                    parsed.section == section
                        && parsed.generation == generation
                        && parsed.patch == patch
                })
            })
            .collect())
    }

    /// The first pack of one section's base generation (`patch` `None`) or of one patch of it, in
    /// key order, when there is one. Bounded: it reads one key, never the whole generation, so a
    /// base bake's per-shard foreign-generation check costs the same whatever packs earlier shards
    /// already wrote create-only into the generation (O(1), not O(packs so far)).
    ///
    /// # Errors
    /// Returns an error when the numbers violate the grammar or the listing fails.
    pub async fn first_pack_key(
        &self,
        section: &str,
        generation: u64,
        patch: Option<u64>,
    ) -> anyhow::Result<Option<String>> {
        let directory = by_pnu_packs::directory(self.lane, section, generation, patch)?;
        let keys = match &self.backend {
            Backend::Local(..) => self.list_directory(&directory).await?,
            Backend::S3(storage) => {
                let request = R2InventoryRequest::new(Some(&directory), Some(1))
                    .context("failed to build the first-pack listing request")?;
                let page = storage
                    .inventory(request)
                    .await
                    .with_context(|| format!("failed to list {directory}"))?;
                page.objects()
                    .iter()
                    .map(|object| object.key.clone())
                    .collect()
            }
        };
        Ok(keys
            .into_iter()
            .filter(|key| {
                by_pnu_packs::parse_pack_key(self.lane, key).is_some_and(|parsed| {
                    parsed.section == section
                        && parsed.generation == generation
                        && parsed.patch == patch
                })
            })
            .min())
    }

    /// Every generation of `section` holding at least one pack, and every patch number used
    /// under any of them, published or not: a new generation or patch is numbered above them, so
    /// a half-written directory is never reused.
    ///
    /// # Errors
    /// Returns an error when the listing fails.
    pub async fn list_pack_numbers(
        &self,
        section: &str,
    ) -> anyhow::Result<(BTreeSet<u64>, BTreeSet<u64>)> {
        let root = format!("{}/{section}/", self.lane.section_packs()?.root);
        let keys = match &self.backend {
            Backend::Local(_, local) => walk_files(&local.join(&root), &root)?,
            Backend::S3(storage) => {
                let request = R2InventoryRequest::new(Some(&root), Some(MAX_R2_INVENTORY_MAX_KEYS))
                    .context("failed to build the pack listing request")?;
                storage
                    .inventory_audit(request)
                    .await
                    .with_context(|| format!("failed to list section packs under {root}"))?
                    .objects()
                    .iter()
                    .map(|object| object.key.clone())
                    .collect()
            }
        };
        let (mut generations, mut patches) = (BTreeSet::new(), BTreeSet::new());
        for key in keys {
            if let Some(parsed) = by_pnu_packs::parse_pack_key(self.lane, &key) {
                generations.insert(parsed.generation);
                patches.extend(parsed.patch);
            }
        }
        Ok((generations, patches))
    }

    /// Stores the exact bytes of a manifest about to be replaced under its content-addressed
    /// history key, create-only. A rollback later names that key.
    ///
    /// # Errors
    /// Returns an error when the key is not a canonical history key or the write fails.
    pub async fn write_manifest_history(
        &self,
        key: &str,
        body: &[u8],
        sha256: &str,
    ) -> anyhow::Result<()> {
        ensure!(
            by_pnu::is_manifest_history_key(self.lane, key),
            "refusing to write {key} : it is not a canonical {} manifest history key",
            self.lane.noun()
        );
        let policy = self.lane.policy()?;
        self.create_only(
            key,
            body,
            sha256,
            &policy.content_type,
            &policy.manifest_cache_control,
        )
        .await
        .map(|_| ())
    }

    /// Stores the lane's gate sample under `key` ([`by_pnu::gate_sample_key`]), create-only.
    ///
    /// # Errors
    /// Returns an error when the write fails.
    pub async fn write_gate_sample(
        &self,
        key: &str,
        body: &[u8],
        sha256: &str,
    ) -> anyhow::Result<()> {
        let policy = self.lane.policy()?;
        self.create_only(
            key,
            body,
            sha256,
            &policy.content_type,
            &policy.manifest_cache_control,
        )
        .await
        .map(|_| ())
    }

    /// Keeps the exact bytes of the last manifest before a change of pack format or document
    /// schema, for the Worker that does not read the change yet: over the one before an earlier
    /// change.
    ///
    /// # Errors
    /// Returns an error when the write fails.
    pub async fn write_manifest_before_change(
        &self,
        body: &[u8],
        sha256: &str,
    ) -> anyhow::Result<()> {
        let policy = self.lane.policy()?;
        self.put(PutObjectRequest {
            key: by_pnu::manifest_before_change_key(self.lane, self.manifest().await?)?,
            body: body.to_vec(),
            content_type: policy.content_type.clone(),
            cache_control: policy.manifest_cache_control.clone(),
            write_mode: ObjectWriteMode::OverwriteAllowed,
            sha256: Some(sha256.to_owned()),
        })
        .await?;
        Ok(())
    }

    async fn create_only(
        &self,
        key: &str,
        body: &[u8],
        sha256: &str,
        content_type: &str,
        cache_control: &str,
    ) -> anyhow::Result<bool> {
        let request = PutObjectRequest {
            key: key.to_owned(),
            body: body.to_vec(),
            content_type: content_type.to_owned(),
            cache_control: cache_control.to_owned(),
            write_mode: ObjectWriteMode::CreateOnly,
            sha256: Some(sha256.to_owned()),
        };
        match self.put(request).await {
            Ok(()) => Ok(true),
            Err(PublishError::ObjectAlreadyExists { key: existing }) if existing == key => {
                let stored = self.read_bytes(key).await?;
                ensure!(
                    stored == body,
                    "serving object {key} already exists with different exact bytes; objects are \
                     create-only and a changed document belongs in a new patch generation"
                );
                Ok(false)
            }
            Err(error) => {
                Err(error).with_context(|| format!("failed to write serving object {key}"))
            }
        }
    }

    /// Reads the serving manifest with the version a later [`Self::write_manifest`] must still
    /// find: the store's `ETag`, or locally the SHA-256 of the bytes. An edition whose manifest is still to
    /// be written reads the one in service, with no version: its own must not be there yet.
    ///
    /// # Errors
    /// Returns an error when the manifest is absent or the provider rejects the read.
    pub async fn read_manifest(&self) -> anyhow::Result<(Vec<u8>, Option<String>)> {
        let manifests = self.manifests().await?;
        let written = manifests.own == manifests.in_service || self.exists(&manifests.own).await?;
        let key = if written {
            &manifests.own
        } else {
            &manifests.in_service
        };
        let (bytes, version) = match &self.backend {
            Backend::Local(..) => {
                let bytes = self.read_bytes(key).await?;
                let version = local_version(&bytes);
                (bytes, version)
            }
            Backend::S3(storage) => storage
                .get_object_bytes_and_e_tag(key)
                .await
                .with_context(|| format!("failed to read the serving manifest {key}"))?,
        };
        Ok((bytes, written.then_some(version)))
    }

    /// Writes a serving manifest, the lane's one deliberately mutable object, as a
    /// compare-and-swap: over the version `expected` names (`If-Match`), or, with no
    /// expected version, only where no manifest exists yet (`If-None-Match: *`).
    ///
    /// The local backend compares then writes; it is a rehearsal store with one writer, and the
    /// comparison is what its tests exercise.
    ///
    /// # Errors
    /// Returns an error when the key is not a manifest key of the lane, the stored manifest is no
    /// longer the expected version (another publish moved it), or the write fails.
    pub async fn write_manifest(
        &self,
        key: &str,
        body: &[u8],
        sha256: &str,
        expected: Option<&str>,
    ) -> anyhow::Result<()> {
        ensure!(
            by_pnu::is_manifest_key(self.lane, key),
            "refusing to write {key} : it is not a {} by-PNU serving manifest key",
            self.lane.noun()
        );
        #[cfg(test)]
        if let Some(race) = &self.race_before_manifest_write {
            race();
        }
        let policy = self.lane.policy()?;
        let request = PutObjectRequest {
            key: key.to_owned(),
            body: body.to_vec(),
            content_type: policy.content_type.clone(),
            cache_control: policy.manifest_cache_control.clone(),
            write_mode: if expected.is_some() {
                ObjectWriteMode::OverwriteAllowed
            } else {
                ObjectWriteMode::CreateOnly
            },
            sha256: Some(sha256.to_owned()),
        };
        let lost = |found: &'static str| {
            anyhow::Error::new(ManifestMoved {
                key: key.to_owned(),
                found,
            })
        };
        #[cfg(test)]
        if self.fail_after_manifest_write {
            let written = match &self.backend {
                Backend::Local(storage, _) => storage.put_object(request).await,
                Backend::S3(..) => Ok(()),
            };
            return written
                .map_err(anyhow::Error::from)
                .and_then(|()| Err(anyhow::anyhow!("connection reset after the write was sent")));
        }
        let Some(expected) = expected else {
            return match self.put(request).await {
                Ok(()) => Ok(()),
                Err(PublishError::ObjectAlreadyExists { .. }) => {
                    Err(lost("a manifest appeared where none was"))
                }
                Err(error) => Err(error)
                    .with_context(|| format!("failed to write the serving manifest {key}")),
            };
        };
        match &self.backend {
            Backend::Local(storage, _) => {
                let current = storage.read_evidence_bytes(key).await.ok();
                if current.as_deref().map(local_version).as_deref() != Some(expected) {
                    return Err(lost("its version is no longer the one read"));
                }
                storage
                    .put_object(request)
                    .await
                    .with_context(|| format!("failed to write the serving manifest {key}"))
            }
            Backend::S3(storage) => match storage
                .put_object_if_match(request, expected)
                .await
                .with_context(|| format!("failed to write the serving manifest {key}"))?
            {
                ConditionalWrite::Written => Ok(()),
                ConditionalWrite::VersionChanged => Err(lost(
                    "the store refused the write: If-Match no longer holds",
                )),
            },
        }
    }

    /// Every key under `prefix`, however many listing pages it takes.
    ///
    /// # Errors
    /// Returns an error when the listing fails.
    pub async fn list_all(&self, prefix: &str) -> anyhow::Result<Vec<String>> {
        match &self.backend {
            Backend::Local(_, local) => walk_files(&local.join(prefix), prefix),
            Backend::S3(storage) => {
                let request =
                    R2InventoryRequest::new(Some(prefix), Some(MAX_R2_INVENTORY_MAX_KEYS))
                        .context("failed to build the listing request")?;
                Ok(storage
                    .inventory_audit(request)
                    .await
                    .with_context(|| format!("failed to list serving objects under {prefix}"))?
                    .objects()
                    .iter()
                    .map(|object| object.key.clone())
                    .collect())
            }
        }
    }

    /// Deletes one object. The only caller retires a superseded pack generation;
    /// every other object of the store stays create-only.
    ///
    /// # Errors
    /// Returns an error when the provider rejects the delete.
    pub async fn delete(&self, key: &str) -> anyhow::Result<()> {
        match &self.backend {
            Backend::Local(_, root) => match std::fs::remove_file(root.join(key)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(error).with_context(|| format!("failed to delete {key}"))
                }
                _ => Ok(()),
            },
            Backend::S3(storage) => storage
                .delete_object(key)
                .await
                .with_context(|| format!("failed to delete serving object {key}")),
        }
    }

    /// Reads the exact stored bytes of one object.
    ///
    /// # Errors
    /// Returns an error when the object is absent or the provider rejects the read.
    pub async fn read_bytes(&self, key: &str) -> anyhow::Result<Vec<u8>> {
        match &self.backend {
            Backend::Local(storage, _) => storage.read_evidence_bytes(key).await,
            Backend::S3(storage) => storage.read_evidence_bytes(key).await,
        }
        .with_context(|| format!("failed to read serving object {key}"))
    }

    /// Reads one object's bytes, `None` when it is absent. Absence is asked of the store (a
    /// HEAD that answers not-found, a missing local file), never inferred from a failed read: a
    /// network failure is an error, not an absence.
    ///
    /// # Errors
    /// Returns an error when the provider rejects the question or the read.
    pub async fn read_optional_bytes(&self, key: &str) -> anyhow::Result<Option<Vec<u8>>> {
        if self.exists(key).await? {
            Ok(Some(self.read_bytes(key).await?))
        } else {
            Ok(None)
        }
    }

    /// Whether one object exists: a HEAD that answers not-found, or a missing local file, is
    /// `false`; a failure to ask is an error.
    ///
    /// # Errors
    /// Returns an error when the provider rejects the question.
    pub async fn exists(&self, key: &str) -> anyhow::Result<bool> {
        match &self.backend {
            Backend::Local(_, root) => Ok(root.join(key).is_file()),
            Backend::S3(storage) => storage
                .object_exists(key)
                .await
                .with_context(|| format!("failed to ask whether serving object {key} exists")),
        }
    }

    async fn put(&self, request: PutObjectRequest) -> Result<(), PublishError> {
        match &self.backend {
            Backend::Local(storage, _) => storage.put_object(request).await,
            Backend::S3(storage) => storage.put_object(request).await,
        }
    }
}

/// The version of a locally stored manifest: the SHA-256 of its bytes.
fn local_version(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

/// `(name, is_directory)` of every entry of a local directory; a missing directory is empty.
fn read_directory(directory: &Path) -> anyhow::Result<Vec<(String, bool)>> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(error).with_context(|| format!("failed to list {}", directory.display()))
        }
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("failed to list {}", directory.display()))?;
        names.push((
            entry.file_name().to_string_lossy().into_owned(),
            entry.path().is_dir(),
        ));
    }
    Ok(names)
}

/// Every file key under a local directory, recursively, named relative to the store root.
fn walk_files(directory: &Path, key_prefix: &str) -> anyhow::Result<Vec<String>> {
    let mut keys = Vec::new();
    for (name, is_dir) in read_directory(directory)? {
        if is_dir {
            keys.extend(walk_files(
                &directory.join(&name),
                &format!("{key_prefix}{name}/"),
            )?);
        } else {
            keys.push(format!("{key_prefix}{name}"));
        }
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::{ByPnuServingStore, ServingEdition};
    use crate::by_pnu_gateway_contract::ByPnuLane;
    use crate::r2_layout::{by_pnu, by_pnu_packs};
    use std::path::PathBuf;

    const UNIT: &str = "9999900000";
    const CHECKSUM: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const LANES: [ByPnuLane; 2] = [ByPnuLane::Parcel, ByPnuLane::Building];

    fn temporary_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "foundation-platform-by-pnu-serving-store-{label}-{}",
            uuid::Uuid::now_v7()
        ))
    }

    #[tokio::test]
    async fn create_only_reuses_identical_bytes_and_refuses_different_bytes() -> anyhow::Result<()>
    {
        for lane in LANES {
            let root = temporary_root("create-only");
            let store = ByPnuServingStore::local(lane, &root)?;
            for patch in [None, Some(1)] {
                let key = by_pnu_packs::pack_key(lane, "documents", 1, patch, UNIT)?;
                let created = store
                    .write_pack_create_only(&key, b"{}\n", CHECKSUM)
                    .await?;
                let reused = store
                    .write_pack_create_only(&key, b"{}\n", CHECKSUM)
                    .await?;
                let collided = store
                    .write_pack_create_only(&key, b"{\"other\":1}\n", CHECKSUM)
                    .await;
                assert!(created, "first write did not create {key}");
                assert!(
                    !reused,
                    "identical re-write of {key} was reported as a fresh create"
                );
                assert!(
                    collided.is_err(),
                    "differing bytes at {key} were silently accepted"
                );
            }
            std::fs::remove_dir_all(&root)?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn each_write_path_refuses_keys_that_are_not_its_own() -> anyhow::Result<()> {
        for lane in LANES {
            let root = temporary_root("refusal");
            let store = ByPnuServingStore::local(lane, &root)?;
            let manifest = by_pnu::manifest_key(lane)?;
            let pack = by_pnu_packs::pack_key(lane, "documents", 1, None, UNIT)?;
            let other_lane = if lane == ByPnuLane::Parcel {
                ByPnuLane::Building
            } else {
                ByPnuLane::Parcel
            };

            assert!(store
                .write_pack_create_only(manifest, b"{}\n", CHECKSUM)
                .await
                .is_err());
            assert!(store
                .write_manifest(&pack, b"{}\n", CHECKSUM, None)
                .await
                .is_err());
            assert!(store
                .write_pack_create_only(
                    &by_pnu_packs::pack_key(other_lane, "documents", 1, None, UNIT)?,
                    b"{}\n",
                    CHECKSUM
                )
                .await
                .is_err());
            assert!(store
                .write_pack_create_only("bronze/vworld/2026/raw.jsonl", b"{}\n", CHECKSUM)
                .await
                .is_err());
            assert!(store
                .write_manifest_history(&pack, b"{}\n", CHECKSUM)
                .await
                .is_err());
            store
                .write_manifest(manifest, b"{}\n", CHECKSUM, None)
                .await?;
            let leaked = root.join("bronze/vworld/2026/raw.jsonl").exists();
            std::fs::remove_dir_all(&root)?;
            assert!(!leaked, "a refused write still produced the object");
        }
        Ok(())
    }

    /// The manifest moves only over the version that was read; a lost race writes nothing.
    #[tokio::test]
    async fn the_manifest_is_replaced_only_over_the_version_read() -> anyhow::Result<()> {
        let lane = ByPnuLane::Parcel;
        let root = temporary_root("manifest-cas");
        let store = ByPnuServingStore::local(lane, &root)?;
        let key = by_pnu::manifest_key(lane)?;
        store.write_manifest(key, b"one\n", CHECKSUM, None).await?;
        let created_twice = store.write_manifest(key, b"two\n", CHECKSUM, None).await;
        let (bytes, version) = store.read_manifest().await?;
        let stale = store
            .write_manifest(key, b"two\n", CHECKSUM, Some("not-the-version"))
            .await;
        store
            .write_manifest(key, b"two\n", CHECKSUM, version.as_deref())
            .await?;
        let replayed = store
            .write_manifest(key, b"three\n", CHECKSUM, version.as_deref())
            .await;
        let (last, _) = store.read_manifest().await?;
        std::fs::remove_dir_all(&root)?;

        assert_eq!(bytes, b"one\n");
        for (label, result) in [
            ("a second first write", created_twice),
            ("a write over an unknown version", stale),
            ("a write over a replaced version", replayed),
        ] {
            let error = result.err().map(|error| format!("{error:#}"));
            assert!(
                error
                    .as_deref()
                    .is_some_and(|message| message.contains("changed while this publish ran")),
                "{label} was not refused as a lost race: {error:?}"
            );
        }
        assert_eq!(last, b"two\n");
        Ok(())
    }

    /// An edition starts from the manifest in service and leaves it as it is; the edition in service is
    /// written in place.
    #[tokio::test]
    async fn an_edition_starts_from_the_one_in_service_and_leaves_it_as_it_is() -> anyhow::Result<()>
    {
        let lane = ByPnuLane::Parcel;
        let root = temporary_root("edition");
        let open = || ByPnuServingStore::local(lane, &root);
        let file = ServingEdition::parse(
            br#"{"schema_version": 1, "edition": "209912-31", "files": {}, "switched_at_utc": "",
                "next": null, "previous": null}"#,
        )?;
        let always = by_pnu::manifest_key(lane)?;
        let next = by_pnu::edition_manifest_key(lane, 32)?;
        let (in_service, own) = (
            open()?.of_edition(always, &file)?,
            open()?.of_edition(&next, &file)?,
        );
        assert!(!own.has_manifest().await?, "the lane serves nothing yet");
        in_service
            .write_manifest(always, b"one\n", CHECKSUM, None)
            .await?;

        assert!(own.has_manifest().await?);
        assert_eq!(own.read_manifest().await?, (b"one\n".to_vec(), None));
        own.write_manifest(own.manifest().await?, b"two\n", CHECKSUM, None)
            .await?;
        let (bytes, version) = own.read_manifest().await?;
        assert_eq!(bytes, b"two\n");
        assert!(
            version.is_some(),
            "its own is replaced in place from now on"
        );
        assert_eq!(in_service.read_manifest().await?.0, b"one\n");
        assert!(in_service.is_in_service().await? && !own.is_in_service().await?);
        assert_eq!(own.kept_manifests().await?.len(), 2);
        assert!(open()?.of_edition("serving/other.json", &file).is_err());
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    /// The per-PNU objects an earlier bake left are written by nothing now; the state still names
    /// their patches.
    #[tokio::test]
    async fn an_empty_patch_directory_is_not_a_patch() -> anyhow::Result<()> {
        let lane = ByPnuLane::Parcel;
        let root = temporary_root("listing");
        let store = ByPnuServingStore::local(lane, &root)?;
        let base = root.join(by_pnu::generation_prefix(lane, 3)?);
        for patch in ["p1", "p4", "p6"] {
            std::fs::create_dir_all(base.join(patch))?;
        }
        for object in ["x.json", "p1/x.json", "p4/x.json"] {
            std::fs::write(base.join(object), b"{}\n")?;
        }
        let patches = store.list_patches_with_objects(3).await?;
        std::fs::remove_dir_all(&root)?;
        // A bucket has no empty directories.
        assert_eq!(patches.into_iter().collect::<Vec<_>>(), vec![1, 4]);
        Ok(())
    }

    /// `first_pack_key` reads one pack of the generation (its smallest base key, patches apart), so
    /// the base bake's foreign-generation check costs the same however many packs earlier shards
    /// already wrote into the generation — it must never need the whole generation.
    #[tokio::test]
    async fn first_pack_key_returns_one_base_pack_apart_from_patches() -> anyhow::Result<()> {
        let lane = ByPnuLane::Parcel;
        let root = temporary_root("first-pack");
        let store = ByPnuServingStore::local(lane, &root)?;
        let section = "documents";
        assert_eq!(
            store.first_pack_key(section, 3, None).await?,
            None,
            "an empty generation has no first pack"
        );
        for unit in ["9999900002", "9999900000", "9999900001"] {
            let key = by_pnu_packs::pack_key(lane, section, 3, None, unit)?;
            store
                .write_pack_create_only(&key, b"{}\n", CHECKSUM)
                .await?;
        }
        let patch = by_pnu_packs::pack_key(lane, section, 3, Some(1), "9999900000")?;
        store
            .write_pack_create_only(&patch, b"{}\n", CHECKSUM)
            .await?;

        let first_base = store.first_pack_key(section, 3, None).await?;
        let first_patch = store.first_pack_key(section, 3, Some(1)).await?;
        std::fs::remove_dir_all(&root)?;

        assert_eq!(
            first_base,
            Some(by_pnu_packs::pack_key(
                lane,
                section,
                3,
                None,
                "9999900000"
            )?),
            "the base read did not return the smallest base pack"
        );
        assert_eq!(
            first_patch,
            Some(patch),
            "the patch read did not return the patch pack"
        );
        Ok(())
    }
}
