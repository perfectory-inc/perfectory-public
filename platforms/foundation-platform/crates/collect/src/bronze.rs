//! The one way into Bronze: a source hands over what it received whole, and the object, its ledger row and its
//! [`Seen`] row follow.

use std::{collections::BTreeMap, io::BufRead as _, sync::Arc};

use anyhow::{bail, ensure, Context as _};
use chrono::{DateTime, NaiveDate, Utc};
use collection_application::{
    plan_public_data_bulk_file, plan_public_data_bulk_file_storage_location,
    ports::BronzeIngestUnitOfWork, public_data_bulk_file_request_params,
    PublicDataBulkFileIdentity, PublicDataBulkFilePlan, PublicDataBulkFilePlanInput,
    PublicDataBulkFileStorageLocationInput,
};
use collection_domain::{
    build_bronze_content_object_key, build_bronze_object_key, BronzeObjectKeyParts,
    IngestionTrigger, SnapshotBasis, SnapshotGranularity,
};
use flate2::read::MultiGzDecoder;
use foundation_outbox::ObjectStorageService;
use foundation_shared_kernel::{ids::IngestionRunId, ObjectKey, Sha256Hex};
use serde_json::{json, Value as JsonValue};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    bronze_file_landing::{
        content_named_payload, land_file, land_stream, Landed, Landing, ProviderFile,
        StreamLanding, StreamPayload,
    },
    bronze_line_objects::{JsonLinesWriter, LineObject, LineObjects, Target},
    bulk_streaming_bronze::BronzeStreamingObjectStorageWriter,
    content_spool::spool_payload,
    media_store::MediaStore,
    mode::{
        releases::{Body, Listed, Spool},
        windows::Given,
    },
    seen::Seen,
    source::Whole,
    spec::{Dataset, Extent, FileFormat, Mode, Spec},
};

/// What an answer that is one page is called in its key.
pub const ONE_PAGE: &str = "page-000001";

/// The part of an answer that is the whole dataset.
pub const NATIONAL: &str = "scope=national";

/// An object Bronze holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Object {
    pub key: String,
    pub bytes: u64,
}

/// The objects `source` holds of `checksums`, by SHA-256; the newest when a checksum has more than one.
///
/// # Errors
/// The ledger refuses.
pub async fn objects_of<'a>(
    ledger: &PgPool,
    source: &str,
    checksums: impl Iterator<Item = &'a str>,
) -> anyhow::Result<BTreeMap<String, Object>> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT object.checksum_sha256, object.object_key, object.size_bytes
           FROM catalog.bronze_object AS object
           JOIN catalog.source_catalog AS source ON source.id = object.source_catalog_id
          WHERE source.slug = $1 AND object.checksum_sha256 = ANY($2)
          ORDER BY object.collected_at, object.object_key",
    )
    .bind(source)
    .bind(checksums.map(str::to_owned).collect::<Vec<_>>())
    .fetch_all(ledger)
    .await
    .with_context(|| format!("failed to read the objects of {source}"))?;
    rows.into_iter()
        .map(|(checksum, key, bytes)| {
            let bytes = u64::try_from(bytes)?;
            Ok((checksum, Object { key, bytes }))
        })
        .collect()
}

/// What lands lines as they come.
pub type LineWriter<'a> =
    JsonLinesWriter<'a, dyn BronzeIngestUnitOfWork + 'a, dyn ObjectStorageService + 'a>;

/// The Bronze source of one dataset in one run.
pub struct Bronze<'a> {
    /// What the dataset gave before, and what this run adds.
    pub seen: Seen,
    /// When the run started: every object's `collected_at`.
    pub at: DateTime<Utc>,
    spec: &'a Spec,
    pub(crate) dataset: &'a Dataset,
    ledger: &'a dyn BronzeIngestUnitOfWork,
    storage: &'a dyn ObjectStorageService,
    /// Where the files its answers name are kept, for a source whose answers name some.
    pub media: Option<MediaStore<'a>>,
    landed: usize,
}

impl<'a> Bronze<'a> {
    #[must_use]
    pub fn new(
        spec: &'a Spec,
        dataset: &'a Dataset,
        seen: Seen,
        ledger: &'a dyn BronzeIngestUnitOfWork,
        storage: &'a dyn ObjectStorageService,
        at: DateTime<Utc>,
    ) -> Self {
        Self {
            seen,
            at,
            spec,
            dataset,
            ledger,
            storage,
            media: None,
            landed: 0,
        }
    }

    /// How many objects this run added: bytes Bronze already held are none.
    #[must_use]
    pub const fn landed(&self) -> usize {
        self.landed
    }

    /// When the newest object Bronze holds of the source was collected, by this run or any before it, a failed one too.
    #[must_use]
    pub fn last_landed_at(&self) -> Option<DateTime<Utc>> {
        if self.landed > 0 {
            Some(self.at)
        } else {
            self.seen.last_landed_at()
        }
    }

    /// Whether the edition the provider calls `id` was received before.
    #[must_use]
    pub fn holds(&self, id: &str) -> bool {
        self.seen.get(&self.dataset.edition_id(id)).is_some()
    }

    /// When the edition the provider calls `id` was last received.
    #[must_use]
    pub fn received_at(&self, id: &str) -> Option<DateTime<Utc>> {
        self.seen.when(&self.dataset.edition_id(id))
    }

    /// Whether the edition `id` is the one that landed last.
    #[must_use]
    pub fn landed_last(&self, id: &str) -> bool {
        self.seen.last_landed() == Some(self.dataset.edition_id(id).as_str())
    }

    /// Lands one file, which the provider calls `id`. Its key names the dataset and the bytes
    /// (`<dataset>--sha256-<hex>.<extension>`), so a file the provider files again under a new id is the same object;
    /// the id stays in the ledger row.
    ///
    /// # Errors
    /// The ledger or the store refuses.
    pub async fn file(&mut self, id: &str, bytes: Vec<u8>, whole: Whole) -> anyhow::Result<()> {
        self.edition(id, bytes, whole, &json!({})).await
    }

    /// As [`Self::file`], an edition of which the provider `said` more than its file does: its ledger row keeps it.
    ///
    /// # Errors
    /// As [`Self::file`].
    pub async fn edition(
        &mut self,
        id: &str,
        bytes: Vec<u8>,
        _whole: Whole,
        said: &JsonValue,
    ) -> anyhow::Result<()> {
        let format = self.format_of(&bytes);
        let item = self.dataset.edition_id(id);
        let identity = self.identity(self.dataset.leaf(), format.extension());
        let file = ProviderFile {
            name: format!("{item}.{}", format.extension()),
            id: item.clone(),
        };
        let landed = self
            .named_by_bytes(identity, bytes, format.content_type(), Some(file), said)
            .await?;
        self.saw(&item, &landed.checksum_sha256, landed.run_id, landed.new)
            .await
    }

    /// Lands one page of a list as the provider sent it, named by the dataset, the page and the bytes: a page that is as it
    /// was is the same object.
    ///
    /// # Errors
    /// The ledger or the store refuses.
    pub async fn listing(&mut self, page: u32, answer: Vec<u8>) -> anyhow::Result<()> {
        let item = format!("{}-{page:04}", self.dataset.leaf());
        let identity = self.identity(item.clone(), "json");
        let landed = self
            .named_by_bytes(identity, answer, "application/json", None, &json!({}))
            .await?;
        self.saw(&item, &landed.checksum_sha256, landed.run_id, landed.new)
            .await
    }

    /// Lands one file a provider gave by the day, under the provider's own name of it.
    ///
    /// # Errors
    /// Bronze holds other bytes under that name, or the ledger or the store refuses.
    pub async fn given(&mut self, file: &Given) -> anyhow::Result<()> {
        if self.seen.get(&file.id) == Some(String::from(Sha256Hex::of(&file.bytes)).as_str()) {
            return Ok(());
        }
        let format = self.format_of(&file.bytes);
        let mut identity = self.identity(file.id.clone(), format.extension());
        identity.provider_snapshot_date = file.day.or(identity.provider_snapshot_date);
        let provider_file = ProviderFile {
            id: file.id.clone(),
            name: file.name.clone(),
        };
        let named = |plan: &mut PublicDataBulkFilePlan| {
            keep(plan, &file.said);
            Ok(())
        };
        let landed = self
            .whole(
                identity,
                file.bytes.to_vec(),
                format.content_type(),
                Some(provider_file),
                named,
            )
            .await?;
        self.saw(&file.id, &landed.checksum_sha256, landed.run_id, landed.new)
            .await
    }

    async fn named_by_bytes(
        &self,
        identity: PublicDataBulkFileIdentity,
        bytes: Vec<u8>,
        content_type: &str,
        provider_file: Option<ProviderFile>,
        said: &JsonValue,
    ) -> anyhow::Result<Landed> {
        let named = |plan: &mut PublicDataBulkFilePlan| {
            keep(plan, said);
            let key = build_bronze_content_object_key(&plan.object_key, &plan.checksum_sha256);
            plan.object_key = key.with_context(|| {
                format!("failed to content-qualify {}", plan.object_key.as_str())
            })?;
            Ok(())
        };
        self.whole(identity, bytes, content_type, provider_file, named)
            .await
    }

    /// Lands one file as `identity` plans it and `named` amends the plan.
    async fn whole(
        &self,
        identity: PublicDataBulkFileIdentity,
        bytes: Vec<u8>,
        content_type: &str,
        provider_file: Option<ProviderFile>,
        named: impl FnOnce(&mut PublicDataBulkFilePlan) -> anyhow::Result<()> + Send,
    ) -> anyhow::Result<Landed> {
        let at = self.at;
        let source = self.spec.catalog_entry(self.dataset, at)?;
        let landing = Landing {
            source: &source,
            trigger: IngestionTrigger::Scheduled,
            run_params: json!({"operation": identity.operation, "objects": 1}),
            records: None,
            provider_file,
            at,
        };
        let plan = |run: IngestionRunId| {
            let mut plan = plan_public_data_bulk_file(PublicDataBulkFilePlanInput {
                source_slug: &source.slug,
                ingest_date: at.date_naive(),
                ingestion_run_id: run,
                identity,
                raw_payload: bytes,
                content_type: content_type.to_owned(),
            })
            .with_context(|| format!("failed to plan a Bronze object of {}", source.slug))?;
            named(&mut plan)?;
            Ok(plan)
        };
        land_file(self.ledger, self.storage, landing, plan).await
    }

    /// The bytes [`Self::file`] landed last as `id`; none when it never did.
    ///
    /// # Errors
    /// The store does not give them.
    pub async fn landed_bytes(
        &self,
        id: &str,
        format: FileFormat,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        let identity = self.identity(self.dataset.leaf(), format.extension());
        self.object(&self.dataset.edition_id(id), identity).await
    }

    /// The lines [`Self::month`] landed last of `month`; none when it never did.
    ///
    /// # Errors
    /// The store does not give them, or they are no text.
    pub async fn month_lines(&self, month: &str) -> anyhow::Result<Option<Vec<String>>> {
        let item = self.dataset.edition_id(month);
        let identity = self.identity(item.clone(), "gz");
        let Some(object) = self.object(&item, identity).await? else {
            return Ok(None);
        };
        std::io::BufReader::new(MultiGzDecoder::new(object.as_slice()))
            .lines()
            .collect::<Result<_, _>>()
            .map(Some)
            .with_context(|| format!("failed to read the lines of {item}"))
    }

    /// The bytes `item` landed last under the key `identity` makes.
    async fn object(
        &self,
        item: &str,
        identity: PublicDataBulkFileIdentity,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        let Some(sha256) = self.seen.get(item) else {
            return Ok(None);
        };
        let location =
            plan_public_data_bulk_file_storage_location(&PublicDataBulkFileStorageLocationInput {
                source_slug: &self.spec.bronze_source(self.dataset)?,
                ingest_date: self.at.date_naive(),
                ingestion_run_id: IngestionRunId::new(Uuid::new_v4()),
                identity,
            })?;
        let key = build_bronze_content_object_key(&location.object_key, sha256)?;
        let bytes = self.storage.read_object_bytes(key.as_str()).await?;
        Ok(Some(bytes))
    }

    /// The names an object of the dataset has in its key.
    fn identity(&self, id: String, extension: &str) -> PublicDataBulkFileIdentity {
        PublicDataBulkFileIdentity {
            operation: self.dataset.operation(),
            provider_file_period: None,
            provider_snapshot_date: Some(self.at.date_naive()),
            provider_file_name: format!("{id}.{extension}"),
            provider_file_id: id,
            provider_updated_at: None,
        }
    }

    fn format_of(&self, bytes: &[u8]) -> FileFormat {
        match self.dataset.mode {
            Mode::Table(_) => FileFormat::Html,
            _ => FileFormat::of(bytes),
        }
    }

    /// Refuses a counted reading that holds nothing, where the dataset may not.
    fn check(&self, whole: &Whole) -> anyhow::Result<()> {
        whole
            .rows()
            .map_or(Ok(()), |rows| self.dataset.check_rows(Extent::Whole, rows))
    }

    /// Lands one pass, which its rows call `id`: every answer's line in one gzip JSON Lines object.
    ///
    /// # Errors
    /// It holds nothing where the dataset may not, a line holds a newline, or the ledger or the store refuses.
    pub async fn pass(&mut self, id: &str, lines: &[String], whole: Whole) -> anyhow::Result<()> {
        self.check(&whole)?;
        let item = self.dataset.edition_id(id);
        let params = json!({ "pass": item });
        let object = self.lines(self.dataset.leaf(), params, lines).await?;
        self.saw_lines(&item, &object).await
    }

    /// Lands every answer's line of one month (`YYYYMM`) in one gzip JSON Lines object, named by the dataset and the month.
    ///
    /// # Errors
    /// As [`Self::pass`].
    pub async fn month(
        &mut self,
        month: &str,
        lines: &[String],
        whole: Whole,
    ) -> anyhow::Result<()> {
        self.check(&whole)?;
        let item = self.dataset.edition_id(month);
        let params = json!({ "deal_ymd": month });
        let object = self.lines(item.clone(), params, lines).await?;
        self.saw_lines(&item, &object).await
    }

    /// Lands the lines of answers that each stand alone in one gzip JSON Lines object, named by the dataset. What they
    /// tell is counted by the next [`Seen::load_answers`].
    ///
    /// # Errors
    /// As [`Self::pass`].
    pub async fn answers(&mut self, lines: &[String], whole: Whole) -> anyhow::Result<()> {
        self.check(&whole)?;
        let object = self
            .lines(self.dataset.leaf(), JsonValue::Null, lines)
            .await?;
        self.landed += usize::from(object.new);
        Ok(())
    }

    /// Lands the lines of answers as they come, an object every few minutes, numbered in the run (`<dataset>-<nnn>`). What
    /// they tell is counted by the next [`Seen::load_answers`]; what landed is told to [`Self::came`].
    ///
    /// # Errors
    /// The dataset is no board, or the writer's contract does not read.
    pub fn lines_as_they_come(&self) -> anyhow::Result<LineWriter<'a>> {
        let dataset = self.dataset;
        let file_id = |number| format!("{}-{number:03}", dataset.leaf());
        self.writer(&dataset.posts()?.operation, Box::new(file_id))
    }

    /// As [`Self::lines_as_they_come`], the objects numbered as the parts of one answer (`<dataset>-part<nnnn>`, from 1).
    ///
    /// # Errors
    /// The writer's contract does not read.
    pub fn parts<'o>(&self, operation: &'o str) -> anyhow::Result<LineWriter<'o>>
    where
        'a: 'o,
    {
        let dataset = self.dataset;
        let file_id = |number| format!("{}-part{:04}", dataset.leaf(), number + 1);
        self.writer(operation, Box::new(file_id))
    }

    fn writer<'o>(
        &self,
        operation: &'o str,
        file_id: Box<dyn Fn(u32) -> String + Send + Sync + 'o>,
    ) -> anyhow::Result<LineWriter<'o>>
    where
        'a: 'o,
    {
        JsonLinesWriter::new(
            LineObjects {
                source: self.spec.catalog_entry(self.dataset, self.at)?,
                operation,
                collected_at: self.at,
                file_id,
                content_qualified: true,
                params: Box::new(|| JsonValue::Null),
            },
            Target::Live {
                uow: self.ledger,
                storage: self.storage,
            },
        )
    }

    /// Counts what [`Self::lines_as_they_come`] landed.
    pub fn came(&mut self, objects: &[LineObject]) {
        self.landed += objects.iter().filter(|object| object.new).count();
    }

    /// Lands the lines of `operation`'s answers in one gzip JSON Lines object, named by the dataset; nothing when there is
    /// none. What they tell is counted by the next [`Seen::load_answers`].
    ///
    /// # Errors
    /// As [`Self::pass`].
    pub async fn screen(&mut self, operation: &str, lines: &[String]) -> anyhow::Result<()> {
        if !lines.is_empty() {
            let leaf = self.dataset.leaf();
            let object = self.object_of(operation, leaf, JsonValue::Null, lines);
            self.landed += usize::from(object.await?.new);
        }
        Ok(())
    }

    async fn lines(
        &self,
        file_id: String,
        params: JsonValue,
        lines: &[String],
    ) -> anyhow::Result<LineObject> {
        let operation = self.dataset.operation();
        self.object_of(&operation, file_id, params, lines).await
    }

    async fn object_of(
        &self,
        operation: &str,
        file_id: String,
        params: JsonValue,
        lines: &[String],
    ) -> anyhow::Result<LineObject> {
        let mut objects = JsonLinesWriter::new(
            LineObjects {
                source: self.spec.catalog_entry(self.dataset, self.at)?,
                operation,
                collected_at: self.at,
                file_id: Box::new(|_| file_id.clone()),
                content_qualified: true,
                params: Box::new(|| params.clone()),
            },
            Target::Live {
                uow: self.ledger,
                storage: self.storage,
            },
        )?;
        objects.push_group(lines).await?;
        let mut landed = objects.finish().await?;
        match (landed.pop(), landed.len()) {
            (Some(object), 0) => Ok(object),
            (_, others) => bail!("{file_id} landed as {} objects: it is one", others + 1),
        }
    }

    async fn saw_lines(&mut self, item: &str, object: &LineObject) -> anyhow::Result<()> {
        let run = object.run_id.context("a live object names its run")?;
        self.saw(item, &object.checksum_sha256, run, object.new)
            .await
    }

    /// Lands one answer as the provider sent it: that to a request for `asked` rows of one `part` of the dataset. It is
    /// [`Self::received`] when this returns.
    ///
    /// # Errors
    /// The part makes no key, or the ledger or the store refuses.
    pub async fn answer(
        &self,
        part: &str,
        asked: u32,
        bytes: Vec<u8>,
        rows: u64,
        whole: Whole,
    ) -> anyhow::Result<Landed> {
        self.check(&whole)?;
        let (operation, at) = (self.dataset.operation(), self.at);
        let source = self.spec.catalog_entry(self.dataset, at)?;
        let params = json!({"operation": operation, "pageNo": 1, "pageSize": asked});
        let identity = format!("{part}/page=000001/page_size={asked}");
        let sha256 = String::from(Sha256Hex::of(&bytes));
        let plan = PublicDataBulkFilePlan {
            object_key: self.answer_key(part, &sha256)?,
            source_partition_key: format!("operation={operation}/{part}/page=000001"),
            dedupe_key: format!("{}:{identity}:sha256={sha256}", source.slug),
            source_identity_key: identity,
            checksum_sha256: sha256,
            size_bytes: bytes.len() as u64,
            content_type: "application/json".to_owned(),
            request_params: params.clone(),
            snapshot_period: None,
            snapshot_date: at.date_naive(),
            snapshot_granularity: SnapshotGranularity::Day,
            snapshot_basis: SnapshotBasis::CollectedAtFallback,
            raw_payload: bytes,
        };
        let landing = Landing {
            source: &source,
            trigger: IngestionTrigger::Scheduled,
            run_params: params,
            records: Some(rows),
            provider_file: None,
            at,
        };
        land_file(self.ledger, self.storage, landing, |_| Ok(plan)).await
    }

    /// The answer the whole dataset landed last; none when it never did.
    ///
    /// # Errors
    /// The store does not give it.
    pub async fn landed_answer(&self) -> anyhow::Result<Option<Vec<u8>>> {
        let Some(sha256) = self.seen.get(ONE_PAGE) else {
            return Ok(None);
        };
        let key = self.answer_key(NATIONAL, sha256)?;
        let bytes = self.storage.read_object_bytes(key.as_str()).await?;
        Ok(Some(bytes))
    }

    fn answer_key(&self, part: &str, sha256: &str) -> anyhow::Result<ObjectKey> {
        let key = build_bronze_object_key(BronzeObjectKeyParts {
            source_slug: &self.spec.bronze_source(self.dataset)?,
            partition_path: &format!("operation={}/{part}", self.dataset.operation()),
            leaf_name: ONE_PAGE,
            extension: "json",
        })?;
        Ok(build_bronze_content_object_key(&key, sha256)?)
    }

    /// Lands one listed file: through the disk under the key its bytes name, or straight into the store under its number
    /// when the provider never uses that again. It is [`Self::received`] when this returns.
    ///
    /// # Errors
    /// The body is not whole or is a page, the disk has no room for it, or the ledger or the store refuses.
    pub async fn stream(
        &self,
        file: &Listed,
        body: Body,
        spool: &Spool<'_>,
    ) -> anyhow::Result<Landed> {
        let (operation, at) = (self.dataset.operation(), self.at);
        let source = self.spec.catalog_entry(self.dataset, at)?;
        let run_id = IngestionRunId::new(Uuid::new_v4());
        let edition = file.edition.trim();
        let day = NaiveDate::parse_from_str(edition, "%Y-%m-%d").ok();
        let identity = PublicDataBulkFileIdentity {
            operation: operation.clone(),
            provider_file_period: (day.is_none() && !matches!(edition, "" | "-"))
                .then(|| edition.to_owned()),
            provider_snapshot_date: day,
            provider_file_id: file.id.clone(),
            provider_file_name: body.name,
            provider_updated_at: file.uploaded,
        };
        let location =
            plan_public_data_bulk_file_storage_location(&PublicDataBulkFileStorageLocationInput {
                source_slug: &source.slug,
                ingest_date: at.date_naive(),
                ingestion_run_id: run_id,
                identity: identity.clone(),
            })
            .with_context(|| format!("failed to plan the Bronze object of {}", file.id))?;
        let payload = if file.once {
            let key = location.object_key.as_str();
            // Asked before the body is read: Bronze refuses a second object at a key only after it was sent whole.
            let writer = match spool.storage.object_size(key).await? {
                Some(held) => {
                    ensure!(
                        held == body.bytes,
                        "{key} holds {held} bytes, the provider announces {}",
                        body.bytes
                    );
                    // Bronze's own copy is read next, minutes for a large one: the provider need not wait on it.
                    drop(body.stream);
                    BronzeStreamingObjectStorageWriter::already_present(
                        spool.storage,
                        body.content_type.clone(),
                    )
                }
                None => BronzeStreamingObjectStorageWriter::new(
                    spool.storage,
                    body.content_type.clone(),
                    body.stream,
                ),
            };
            StreamPayload {
                object_key: location.object_key.clone(),
                content_type: body.content_type,
                size_bytes: body.bytes,
                checksum_sha256: None,
                writer,
            }
        } else {
            let spooled = spool_payload(
                &spool.dir,
                body.stream,
                &body.content_type,
                body.bytes,
                &file.id,
            )
            .await?;
            content_named_payload(
                spool.storage,
                &location,
                &body.content_type,
                Arc::new(spooled).hashed_file(),
            )
            .await?
        };
        land_stream(
            self.ledger,
            StreamLanding {
                source: &source,
                trigger: IngestionTrigger::Scheduled,
                run_id,
                run_params: json!({"operation": operation, "objects": 1}),
                location,
                payload,
                request_params: public_data_bulk_file_request_params(&identity),
                provider_file: ProviderFile {
                    id: identity.provider_file_id,
                    name: identity.provider_file_name,
                },
                provider_updated_at: identity.provider_updated_at,
                at,
            },
        )
        .await
    }

    /// Records what [`Self::stream`] or [`Self::answer`] landed as `item`.
    ///
    /// # Errors
    /// The ledger refuses.
    pub async fn received(&mut self, item: &str, landed: &Landed) -> anyhow::Result<()> {
        self.saw(item, &landed.checksum_sha256, landed.run_id, landed.new)
            .await
    }

    async fn saw(
        &mut self,
        item: &str,
        checksum: &str,
        run: IngestionRunId,
        new: bool,
    ) -> anyhow::Result<()> {
        if new {
            self.landed += 1;
            tracing::info!(item, "landed");
            self.seen.landed(item, checksum, run, self.at).await
        } else {
            self.seen.note(item, checksum, self.at).await
        }
    }
}

/// Keeps in the plan's ledger row what the provider `said` of the file.
fn keep(plan: &mut PublicDataBulkFilePlan, said: &JsonValue) {
    for (name, said) in said.as_object().into_iter().flatten() {
        plan.request_params[name] = said.clone();
    }
}
