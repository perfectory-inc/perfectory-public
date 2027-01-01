//! The one way into Bronze: a source hands over what it received whole, and the file, the record of it ([`Ledger`]) and what
//! the run knows ([`Seen`]) follow.

use std::{io::BufRead as _, sync::Arc};

use anyhow::Context as _;
use chrono::{DateTime, NaiveDate, Utc};
use collection_domain::{
    build_bronze_content_object_key, build_bronze_file_key, build_bronze_object_key,
    BronzeObjectKeyParts,
};
use flate2::read::MultiGzDecoder;
use foundation_outbox::{ObjectStorageService, ObjectStorageStreamingService};
use foundation_shared_kernel::Sha256Hex;
use serde_json::{json, Value as JsonValue};
use sqlx::PgPool;

use crate::{
    bronze_line_objects::{self, gzipped, JsonLinesWriter},
    content_spool::spool_payload,
    media_store::MediaStore,
    mode::{
        releases::{Body, Listed, Spool},
        windows::Given,
    },
    put::{put_file, put_stream, HashedLocalFile, Put},
    received::{Came, Landed, Ledger, Rule},
    seen::Seen,
    source::Whole,
    spec::{Dataset, Extent, FileFormat, Mode, Spec},
};

/// What an answer that is one page is called in its key.
pub const ONE_PAGE: &str = "page-000001";

/// The part of an answer that is the whole dataset.
pub const NATIONAL: &str = "scope=national";

/// The Bronze source of one dataset in one run.
pub struct Bronze<'a> {
    /// What the dataset gave before, and what this run adds.
    pub seen: Seen,
    pub(crate) dataset: &'a Dataset,
    ledger: Ledger<'a>,
    /// Where the files its answers name are kept, for a source whose answers name some.
    pub media: Option<MediaStore<'a>>,
    landed: usize,
}

impl<'a> Bronze<'a> {
    /// The dataset as `seen` knows it. What comes of it is written down beside its files alone.
    ///
    /// # Errors
    /// The dataset is no Bronze source.
    pub fn new(
        spec: &Spec,
        dataset: &'a Dataset,
        seen: Seen,
        storage: &'a dyn ObjectStorageService,
        at: DateTime<Utc>,
    ) -> anyhow::Result<Self> {
        let ledger = Ledger {
            source: spec.bronze_source(dataset)?,
            storage,
            tables: None,
            rule: None,
            at,
        };
        Ok(Self {
            seen,
            dataset,
            ledger,
            media: None,
            landed: 0,
        })
    }

    /// The dataset as `tables` know it, once everything that came of it before is in them. `rule` counts what its files
    /// tell, when each holds many answers.
    ///
    /// # Errors
    /// As [`Self::new`], or as [`Ledger::open`].
    pub async fn open(
        spec: &Spec,
        dataset: &'a Dataset,
        rule: Option<Rule>,
        storage: &'a dyn ObjectStorageService,
        tables: &PgPool,
        at: DateTime<Utc>,
    ) -> anyhow::Result<Self> {
        let mut out = Self::new(spec, dataset, Seen::default(), storage, at)?;
        out.ledger.tables = Some(tables.clone());
        out.ledger.rule = rule;
        out.seen = out.ledger.open().await?;
        Ok(out)
    }

    /// When the run started.
    #[must_use]
    pub const fn at(&self) -> DateTime<Utc> {
        self.ledger.at
    }

    /// How many files this run added: one Bronze already held in its place is none.
    #[must_use]
    pub const fn landed(&self) -> usize {
        self.landed
    }

    /// When the newest file Bronze holds of the source was collected, by this run or any before it, a failed one too.
    #[must_use]
    pub fn last_landed_at(&self) -> Option<DateTime<Utc>> {
        self.seen.last_landed_at()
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

    /// Keeps what the provider says of `item` now, when that is something new.
    ///
    /// # Errors
    /// The ledger refuses.
    pub async fn note(&mut self, item: &str, now: &str) -> anyhow::Result<()> {
        if self.seen.get(item) != Some(now) {
            self.ledger.note(item, now).await?;
            self.seen.give(item, now, self.at());
        }
        Ok(())
    }

    /// Lands one file, which the provider calls `id`. Its key names the dataset and the bytes
    /// (`<dataset>--sha256-<hex>.<extension>`), so a file the provider files again under a new id is the same object;
    /// the id stays in the record of it.
    ///
    /// # Errors
    /// The ledger or the store refuses.
    pub async fn file(&mut self, id: &str, bytes: Vec<u8>, whole: Whole) -> anyhow::Result<()> {
        self.edition(id, bytes, whole, &json!({})).await
    }

    /// As [`Self::file`], an edition of which the provider `said` more than its file does: its record keeps it.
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
        let key = self.key(&self.dataset.leaf(), format.extension(), Some(&bytes))?;
        let name = format!("{item}.{}", format.extension());
        let said = self.said_of_a_file(&item, &name, said);
        self.whole(&item, key, format.content_type(), None, said, bytes)
            .await
    }

    /// Lands one page of a list as the provider sent it, named by the dataset, the page and the bytes: a page that is as it
    /// was is the same object.
    ///
    /// # Errors
    /// The ledger or the store refuses.
    pub async fn listing(&mut self, page: u32, answer: Vec<u8>) -> anyhow::Result<()> {
        let item = format!("{}-{page:04}", self.dataset.leaf());
        let key = self.key(&item, "json", Some(&answer))?;
        let said = json!({"operation": self.dataset.operation()});
        self.whole(&item, key, "application/json", None, said, answer)
            .await
    }

    /// Lands one file a provider gave by the day, under the provider's own name of it.
    ///
    /// # Errors
    /// Bronze holds other bytes under that name, or the ledger or the store refuses.
    pub async fn given(&mut self, file: &Given) -> anyhow::Result<()> {
        let format = self.format_of(&file.bytes);
        let key = self.key(&file.id, format.extension(), None)?;
        let said = self.said_of_a_file(&file.id, &file.name, &file.said);
        let bytes = file.bytes.to_vec();
        self.whole(&file.id, key, format.content_type(), file.day, said, bytes)
            .await
    }

    /// Lands one file as `item`; one that `item` gave last is there already.
    async fn whole(
        &mut self,
        item: &str,
        key: String,
        content_type: &str,
        day: Option<NaiveDate>,
        said: JsonValue,
        bytes: Vec<u8>,
    ) -> anyhow::Result<()> {
        if self.seen.get(item) == Some(Sha256Hex::of(&bytes).as_str()) {
            return Ok(());
        }
        let came = Came {
            item: Some(item.to_owned()),
            key,
            content_type: content_type.to_owned(),
            day,
            said,
        };
        let landed = self.ledger.land(came, bytes).await?;
        self.received(item, &landed);
        Ok(())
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
        let item = self.dataset.edition_id(id);
        self.object(&item, &self.dataset.leaf(), format.extension())
            .await
    }

    /// The lines [`Self::month`] landed last of `month`; none when it never did.
    ///
    /// # Errors
    /// The store does not give them, or they are no text.
    pub async fn month_lines(&self, month: &str) -> anyhow::Result<Option<Vec<String>>> {
        let item = self.dataset.edition_id(month);
        let Some(object) = self.object(&item, &item, "gz").await? else {
            return Ok(None);
        };
        std::io::BufReader::new(MultiGzDecoder::new(object.as_slice()))
            .lines()
            .collect::<Result<_, _>>()
            .map(Some)
            .with_context(|| format!("failed to read the lines of {item}"))
    }

    /// The bytes `item` landed last under the key `id` and they make.
    async fn object(
        &self,
        item: &str,
        id: &str,
        extension: &str,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        let Some(sha256) = self.seen.get(item) else {
            return Ok(None);
        };
        let key = self.key_named_by(id, extension, Some(sha256))?;
        Ok(Some(self.ledger.storage.read_object_bytes(&key).await?))
    }

    /// The key of the dataset's file `id`, named by `bytes` too when they are given.
    fn key(&self, id: &str, extension: &str, bytes: Option<&[u8]>) -> anyhow::Result<String> {
        let sha256 = bytes.map(|bytes| String::from(Sha256Hex::of(bytes)));
        self.key_named_by(id, extension, sha256.as_deref())
    }

    fn key_named_by(
        &self,
        id: &str,
        extension: &str,
        sha256: Option<&str>,
    ) -> anyhow::Result<String> {
        let (source, operation) = (&self.ledger.source, self.dataset.operation());
        let key = build_bronze_file_key(source, &operation, id, extension, sha256)
            .with_context(|| format!("{id:?} of {source} makes no key"))?;
        Ok(key.as_str().to_owned())
    }

    /// What the record of the provider's own file `id` keeps: `said`, and what every such file says.
    fn said_of_a_file(&self, id: &str, name: &str, said: &JsonValue) -> JsonValue {
        let mut all = json!({
            "operation": self.dataset.operation(),
            "provider_file_id": id,
            "provider_file_name": name,
        });
        for (word, said) in said.as_object().into_iter().flatten() {
            all[word] = said.clone();
        }
        all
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
    /// It holds nothing where the dataset may not, there is no line or one holds a newline, or the ledger or the store
    /// refuses.
    pub async fn pass(&mut self, id: &str, lines: &[String], whole: Whole) -> anyhow::Result<()> {
        self.check(&whole)?;
        let item = self.dataset.edition_id(id);
        let said = json!({ "pass": item });
        self.lines_of(&item, &self.dataset.leaf(), said, lines)
            .await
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
        let said = json!({ "deal_ymd": month });
        self.lines_of(&item, &item, said, lines).await
    }

    /// Lands `lines` as `item` in the object named by `id`; the ones `item` gave last are there already.
    async fn lines_of(
        &mut self,
        item: &str,
        id: &str,
        said: JsonValue,
        lines: &[String],
    ) -> anyhow::Result<()> {
        let object = gzipped(lines)?;
        if self.seen.get(item) == Some(Sha256Hex::of(&object).as_str()) {
            return Ok(());
        }
        let operation = self.dataset.operation();
        let as_item = Some(item.to_owned());
        let landed =
            bronze_line_objects::land(&self.ledger, &operation, id, as_item, said, object).await?;
        self.received(item, &landed);
        Ok(())
    }

    /// Lands the lines of answers that each stand alone in one gzip JSON Lines object, named by the dataset.
    ///
    /// # Errors
    /// As [`Self::pass`].
    pub async fn answers(&mut self, lines: &[String], whole: Whole) -> anyhow::Result<()> {
        self.check(&whole)?;
        self.screen(&self.dataset.operation(), lines).await
    }

    /// Lands the lines of `operation`'s answers in one gzip JSON Lines object, named by the dataset; nothing when there is
    /// none.
    ///
    /// # Errors
    /// As [`Self::pass`].
    pub async fn screen(&mut self, operation: &str, lines: &[String]) -> anyhow::Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        let (id, object) = (self.dataset.leaf(), gzipped(lines)?);
        let said = JsonValue::Null;
        let landed =
            bronze_line_objects::land(&self.ledger, operation, &id, None, said, object).await?;
        self.came(&[landed]);
        Ok(())
    }

    /// Lands the lines of answers as they come, an object every few minutes, numbered in the run (`<dataset>-<nnn>`). What
    /// landed is told to [`Self::came`].
    ///
    /// # Errors
    /// The dataset is no board, or the writer's contract does not read.
    pub fn lines_as_they_come(&self) -> anyhow::Result<JsonLinesWriter<'a>> {
        let (leaf, operation) = (self.dataset.leaf(), &self.dataset.posts()?.operation);
        JsonLinesWriter::new(self.ledger.clone(), operation, move |number| {
            format!("{leaf}-{number:03}")
        })
    }

    /// As [`Self::lines_as_they_come`], the objects numbered as the parts of one answer (`<dataset>-part<nnnn>`, from 1).
    ///
    /// # Errors
    /// The writer's contract does not read.
    pub fn parts(&self, operation: &str) -> anyhow::Result<JsonLinesWriter<'a>> {
        let leaf = self.dataset.leaf();
        JsonLinesWriter::new(self.ledger.clone(), operation, move |number| {
            format!("{leaf}-part{:04}", number + 1)
        })
    }

    /// Lands one answer as the provider sent it, as `item`: that to a request for `asked` rows of one `part` of the dataset.
    ///
    /// # Errors
    /// The part makes no key, or the ledger or the store refuses.
    pub async fn answer(
        &mut self,
        item: &str,
        part: &str,
        asked: u32,
        bytes: Vec<u8>,
        whole: Whole,
    ) -> anyhow::Result<()> {
        self.check(&whole)?;
        let key = self.answer_key(part, Sha256Hex::of(&bytes).as_str())?;
        let said = json!({"operation": self.dataset.operation(), "pageNo": 1, "pageSize": asked});
        self.whole(item, key, "application/json", None, said, bytes)
            .await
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
        Ok(Some(self.ledger.storage.read_object_bytes(&key).await?))
    }

    fn answer_key(&self, part: &str, sha256: &str) -> anyhow::Result<String> {
        let key = build_bronze_object_key(BronzeObjectKeyParts {
            source_slug: &self.ledger.source,
            partition_path: &format!("operation={}/{part}", self.dataset.operation()),
            leaf_name: ONE_PAGE,
            extension: "json",
        })?;
        let key = build_bronze_content_object_key(&key, sha256)?;
        Ok(key.as_str().to_owned())
    }

    /// Lands one listed file: through the disk under the key its bytes name, or straight into the store under its number
    /// when the provider never uses that again. It is told to [`Self::received`] when this returns.
    ///
    /// # Errors
    /// The body is not whole or is a page, the disk has no room for it, or the ledger or the store refuses.
    pub async fn stream(
        &self,
        file: &Listed,
        body: Body,
        spool: &Spool<'_>,
    ) -> anyhow::Result<Landed> {
        // Told before the provider sends it: a file that cannot be kept is not received.
        let (extension, _) = kept_by(file, &body.name)?;
        if file.once {
            let key = self.key(&file.id, &extension, None)?;
            let put = put_stream(
                spool.storage,
                &key,
                &body.content_type,
                body.bytes,
                body.stream,
            );
            let put = put.await?;
            return self
                .listed(file, &body.name, &body.content_type, key, put)
                .await;
        }
        let spooled = spool_payload(
            &spool.dir,
            body.stream,
            &body.content_type,
            body.bytes,
            &file.id,
        );
        let whole = Arc::new(spooled.await?).hashed_file();
        self.on_disk(file, &body.name, &body.content_type, whole, spool.storage)
            .await
    }

    /// As [`Self::stream`], a listed file the provider sent under `name`, whole and on the disk already.
    ///
    /// # Errors
    /// It is a page, or the ledger or the store refuses.
    pub async fn on_disk(
        &self,
        file: &Listed,
        name: &str,
        content_type: &str,
        whole: HashedLocalFile,
        storage: &dyn ObjectStorageStreamingService,
    ) -> anyhow::Result<Landed> {
        let (extension, _) = kept_by(file, name)?;
        let key = self.key_named_by(&file.id, &extension, Some(&whole.checksum_sha256))?;
        let put = put_file(storage, &key, content_type, whole).await?;
        self.listed(file, name, content_type, key, put).await
    }

    /// Writes down that a listed file came; one it gave last is there already.
    async fn listed(
        &self,
        file: &Listed,
        name: &str,
        content_type: &str,
        key: String,
        put: Put,
    ) -> anyhow::Result<Landed> {
        let item = file.item();
        if self.seen.get(&item) == Some(put.sha256.as_str()) {
            return Ok(Landed {
                key,
                sha256: put.sha256,
                bytes: put.bytes,
                new: false,
            });
        }
        let (_, day) = kept_by(file, name)?;
        let said =
            json!({"provider_file_period": file.edition, "provider_updated_at": file.uploaded});
        let came = Came {
            item: Some(item),
            key,
            content_type: content_type.to_owned(),
            day,
            said: self.said_of_a_file(&file.id, name, &said),
        };
        self.ledger.came(came, put, None).await
    }

    /// Adds what [`Self::stream`] landed as `item` to what this run knows.
    pub fn received(&mut self, item: &str, landed: &Landed) {
        self.seen.give(item, &landed.sha256, self.at());
        self.added(Some(item), landed);
    }

    /// Adds the objects of [`Self::lines_as_they_come`] and [`Self::parts`] to what this run landed.
    pub fn came(&mut self, objects: &[Landed]) {
        for landed in objects {
            self.added(None, landed);
        }
    }

    fn added(&mut self, item: Option<&str>, landed: &Landed) {
        if landed.new {
            self.landed += 1;
            tracing::info!(item, key = landed.key, "landed");
            self.seen.landed(item, self.at());
        }
    }
}

/// What a listed file sent under `name` is kept by: its extension, and the day it is of.
fn kept_by(file: &Listed, name: &str) -> anyhow::Result<(String, Option<NaiveDate>)> {
    let (_, extension) = name
        .rsplit_once('.')
        .with_context(|| format!("{name:?} has no extension"))?;
    Ok((extension.to_ascii_lowercase(), file.day()?))
}
