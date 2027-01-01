//! A file a service answers from, left by a lane in the work store: one per scope, named by its digest, and a
//! record that names the newest. The lane publishes, the service's tasks take, and both read the layout here.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
    ffi::OsString,
    marker::PhantomData,
    path::{Path, PathBuf},
};

use hmac::{Hmac, Mac as _};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{R2InventoryObject, R2InventoryRequest, R2ObjectStorage, WorkStoreSettings};
use crate::errors::PublishError;

/// What a kind of serving file is called: its record is `<name>.json`, its object `<name>-<sha256>.<extension>`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServingFileKind {
    /// The name every file of the kind starts with. A change of a file's tables takes a new name: a data API that finds
    /// a file without a table it reads does not start, and its deployment is rolled back.
    pub name: Cow<'static, str>,
    /// The object's extension.
    pub extension: &'static str,
}

/// The data API's `DuckDB` copy (`config/search-index.contract.json` `serving_files.parcels`).
pub const PARCEL_COPY: ServingFileKind = ServingFileKind {
    name: Cow::Borrowed("parcels"),
    extension: "duckdb",
};

/// The data API's deals by kind and contract years (`serving_files.deals_by_year`), of every 시도 at once and in parts,
/// so a day's new deals write the files of the years they are of.
pub const DEAL_YEARS: ServingFileKind = ServingFileKind {
    name: Cow::Borrowed("deals-by-year"),
    extension: "duckdb",
};

/// The data API's facilities near parcels (`serving_files.nearby`), of every 시도 at once; `nearby` alone was the file
/// that counted the stores by cell.
pub const NEARBY_COPY: ServingFileKind = ServingFileKind {
    name: Cow::Borrowed("nearby-points"),
    extension: "duckdb",
};

/// The data API's registered factories as points (`serving_files.factory_points`), of every 시도 at once.
pub const FACTORY_POINTS: ServingFileKind = ServingFileKind {
    name: Cow::Borrowed("factory-points"),
    extension: "duckdb",
};

/// How many digits the place registry's snapshot in a file's name has at most: a sha256 has 64 characters.
const MOST_SNAPSHOT_DIGITS: usize = 19;

impl ServingFileKind {
    /// The files of this kind in an edition of the parcels whose list names `record`; those at the place the kind always
    /// had when it names none.
    ///
    /// # Errors
    /// `record` is no record of this kind.
    pub fn at(&self, record: Option<&str>) -> Result<Self, PublishError> {
        let Some(record) = record else {
            return Ok(self.clone());
        };
        let file = record.rsplit('/').next().unwrap_or_default();
        let name = file
            .strip_suffix(".json")
            .filter(|name| {
                let edition = name.strip_prefix(&*self.name);
                edition.is_some() && edition == edition_in(&self.name, file)
            })
            .ok_or_else(|| refused(format!("{record:?} is no record of {}", self.name)))?;
        Ok(Self {
            name: name.to_owned().into(),
            extension: self.extension,
        })
    }

    /// The files of this kind in the edition built from the place registry's snapshot `registry`: a record and objects
    /// of their own, which no reader of another edition's takes.
    #[must_use]
    pub fn of_registry(&self, registry: i64) -> Self {
        Self {
            name: format!("{}-{registry}", self.name).into(),
            extension: self.extension,
        }
    }

    /// What follows the name of `kind` in this one's, the same kind in an edition: nothing at the place it always had.
    #[must_use]
    pub fn edition_of(&self, kind: &Self) -> &str {
        self.name.strip_prefix(&*kind.name).unwrap_or_default()
    }

    /// What a task calls this one's copy on its volume, where it calls that of `kind`, of no edition, `file`: two editions
    /// lie there side by side.
    #[must_use]
    pub fn file_as(&self, kind: &Self, file: &str) -> String {
        let (stem, extension) = file.split_at(file.find('.').unwrap_or(file.len()));
        format!("{stem}{}{extension}", self.edition_of(kind))
    }
}

/// What follows the name of `kind` in the name of `file`, a record or an object of it, by the edition it is of: `-` and
/// the registry's snapshot, or nothing at the place the kind always had. `None` when it is another kind's.
fn edition_in<'a>(kind: &str, file: &'a str) -> Option<&'a str> {
    let ends = |rest: &str| rest.is_empty() || rest.starts_with('.');
    let rest = file.strip_prefix(kind)?;
    if ends(rest) {
        return Some("");
    }
    let after = rest.strip_prefix('-')?;
    let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let left = &after[digits..];
    let snapshot =
        (1..=MOST_SNAPSHOT_DIGITS).contains(&digits) && (ends(left) || left.starts_with('-'));
    Some(if snapshot { &rest[..=digits] } else { "" })
}

/// The search engine's index of the names in the edition whose copy is `parcels`.
///
/// It is `index` where the copy always was, with the same ending as the copy's in another. One engine holds the index
/// of every edition still read.
#[must_use]
pub fn names_index(index: &str, parcels: &ServingFileKind) -> String {
    format!("{index}{}", parcels.edition_of(&PARCEL_COPY))
}

/// What the record of a names snapshot starts with, before its engine's release.
const NAMES: &str = "names-";

/// The search engine's snapshot of the names, taken by `engine_image` (`…:v1.2.3`): an engine imports only its own
/// release's or an older one's, so the release is in the name.
///
/// # Errors
/// `engine_image` has no tag.
pub fn names_snapshot(engine_image: &str) -> Result<ServingFileKind, PublishError> {
    let (_, release) = engine_image
        .rsplit_once(':')
        .filter(|(_, release)| !release.is_empty())
        .ok_or_else(|| refused(format!("{engine_image:?} names no engine release")))?;
    Ok(ServingFileKind {
        name: format!("{NAMES}{release}").into(),
        extension: "snapshot",
    })
}

/// The words said for a region, each with the names in force it stands for: the engine's `synonyms`.
pub type SaidNames = BTreeMap<String, Vec<String>>;

/// What the names' snapshot says about itself.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct NamesAbout {
    /// The table's commit the index the run filled holds.
    pub version_seq: i64,
    /// The snapshot of that commit.
    pub snapshot_id: i64,
    /// How many names it holds.
    pub names: usize,
    /// The words said for the regions as its engine holds them (none in a record written before the lane said them).
    #[serde(default)]
    pub said: SaidNames,
    /// Those words of each index of names it holds, by the index (none in a record of the days it held one).
    #[serde(default)]
    pub indexes: BTreeMap<String, SaidNames>,
}

impl NamesAbout {
    /// The words said for the regions in each index the snapshot holds, `index` being the one of no edition.
    #[must_use]
    pub fn said_by_index(self, index: &str) -> BTreeMap<String, SaidNames> {
        if self.indexes.is_empty() {
            return BTreeMap::from([(index.to_owned(), self.said)]);
        }
        self.indexes
    }
}

/// The search engine's key of `uid` under `master_key`, which a snapshot carries by its `uid` alone.
///
/// It is the hexadecimal HMAC-SHA256 of the uid (Meilisearch docs, Keys API); the image check asks the engine with it.
///
/// # Errors
/// `master_key` is no key.
pub fn search_only_key(master_key: &str, uid: &str) -> Result<String, PublishError> {
    let mut mac = Hmac::<Sha256>::new_from_slice(master_key.as_bytes())
        .map_err(|error| refused(format!("the engine's master key is no key: {error}")))?;
    mac.update(uid.as_bytes());
    Ok(format!("{:x}", mac.finalize().into_bytes()))
}

/// The record of one scope's newest file.
///
/// Its object is named by its digest, so a record never names bytes a later run rewrote; the file before it is kept
/// for a task that read the record just before.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ServingFile<T> {
    /// The object's key.
    pub key: String,
    /// The lowercase hexadecimal sha256 of its bytes.
    pub sha256: String,
    /// Its size.
    pub bytes: u64,
    /// The file the record named before.
    pub previous: Option<String>,
    /// What the lane says about it.
    #[serde(flatten)]
    pub about: T,
}

/// The record of a kind kept in parts, each a file of its own by its name: a run writes the parts that moved, a task takes
/// the ones it does not hold, and the record puts them all in service at once.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ServingParts<T> {
    /// Each part's newest file.
    pub parts: BTreeMap<String, ServingFile<T>>,
    /// The files of the parts the record before named and this one does not: a task may still take them by that one, so
    /// the next record's writer deletes them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retired: Vec<String>,
}

impl<T> ServingParts<T> {
    /// The files as one text: it changes when any part does.
    #[must_use]
    pub fn edition(&self) -> String {
        let held: Vec<&str> = self
            .parts
            .values()
            .map(|part| part.sha256.as_str())
            .collect();
        held.join(" ")
    }
}

/// The name of the record a task keeps beside the parts it took.
const PARTS_RECORD: &str = "parts.json";

/// Where `part` lies in the directory a task keeps its parts in: named by its bytes, so a part that did not move is not
/// taken again and one that did never replaces a file being read.
#[must_use]
pub fn part_path<T>(dir: &Path, part: &ServingFile<T>) -> PathBuf {
    dir.join(format!("{}.part", part.sha256))
}

/// The record of the parts `dir` holds; `None` when none were settled there.
#[must_use]
pub fn settled_parts<T: DeserializeOwned>(dir: &Path) -> Option<ServingParts<T>> {
    serde_json::from_slice(&std::fs::read(dir.join(PARTS_RECORD)).ok()?).ok()
}

/// Makes `parts` the ones `dir` holds: writes their record, then removes every other file.
///
/// # Errors
/// The record cannot be written, or a file not removed.
pub fn settle_parts<T: Serialize>(dir: &Path, parts: &ServingParts<T>) -> Result<(), PublishError> {
    write_record(parts, &dir.join(PARTS_RECORD))?;
    let mut kept: HashSet<OsString> = HashSet::from([PARTS_RECORD.into()]);
    for part in parts.parts.values() {
        kept.extend(part_path(dir, part).file_name().map(OsString::from));
    }
    let clear = || -> std::io::Result<()> {
        for file in std::fs::read_dir(dir)? {
            let file = file?;
            if !kept.contains(&file.file_name()) {
                std::fs::remove_file(file.path())?;
            }
        }
        Ok(())
    };
    clear().map_err(|error| refused(format!("failed to clear {}: {error}", dir.display())))
}

/// Removes from `dir`, a task's volume, the copies of one kind in every edition `kept` does not name.
///
/// The kind is called `file` there ([`ServingFileKind::file_as`]) and an edition as [`ServingFileKind::edition_of`]
/// names it. What lies beside a copy goes with it.
///
/// # Errors
/// The directory does not read, or a file is not removed.
pub fn keep_editions_in(dir: &Path, file: &str, kept: &[&str]) -> Result<(), PublishError> {
    let stem = file.split('.').next().unwrap_or(file);
    let clear = || -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let edition = name.to_str().and_then(|name| edition_in(stem, name));
            if edition.is_none_or(|edition| kept.contains(&edition)) {
                continue;
            }
            if entry.file_type()?.is_dir() {
                std::fs::remove_dir_all(entry.path())?;
            } else {
                std::fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    };
    clear().map_err(|error| refused(format!("failed to clear {}: {error}", dir.display())))
}

/// Where a lane leaves one kind of file for its scope: `<root><scope>/` of the work store.
pub struct ServingFileStore<T> {
    storage: R2ObjectStorage,
    kind: ServingFileKind,
    root: String,
    prefix: String,
    about: PhantomData<fn() -> T>,
}

impl<T: DeserializeOwned + Serialize + Send + Sync> ServingFileStore<T> {
    /// The store of `scope`'s files (two-digit 시도; empty for every one) under `root`, which ends in `/`.
    ///
    /// # Errors
    /// `root` does not end in `/`, or the store cannot be reached with the settings.
    pub async fn open(
        settings: &WorkStoreSettings,
        root: &str,
        scope: &[String],
        kind: ServingFileKind,
    ) -> Result<Self, PublishError> {
        if !root.ends_with('/') {
            return Err(refused(format!(
                "the serving prefix {root:?} does not end in /"
            )));
        }
        let scope = if scope.is_empty() {
            "all".to_owned()
        } else {
            scope.join("-")
        };
        Ok(Self {
            storage: R2ObjectStorage::work_store(settings).await?,
            kind,
            root: root.to_owned(),
            prefix: format!("{root}{scope}/"),
            about: PhantomData,
        })
    }

    /// The record of the scope's newest file, or `None`.
    ///
    /// # Errors
    /// The store refuses, or the record does not read.
    pub async fn record(&self) -> Result<Option<ServingFile<T>>, PublishError> {
        self.record_at(&self.record_key()).await
    }

    /// The record of the scope's parts, or `None`.
    ///
    /// # Errors
    /// The store refuses, or the record does not read.
    pub async fn parts(&self) -> Result<Option<ServingParts<T>>, PublishError> {
        self.record_at(&self.record_key()).await
    }

    fn record_key(&self) -> String {
        format!("{}{}.json", self.prefix, self.kind.name)
    }

    /// The key of the scope's record once a lane has written it; `None` before.
    ///
    /// # Errors
    /// The store refuses.
    pub async fn written(&self) -> Result<Option<String>, PublishError> {
        let key = self.record_key();
        Ok(self.storage.object_exists(&key).await?.then_some(key))
    }

    /// The record a task serves by: the scope's own, else the one written last under any scope, so a scope no lane
    /// has written yet is answered from the file before it. `None` when no scope has one.
    ///
    /// # Errors
    /// The store refuses, or the record does not read.
    pub async fn record_to_serve(&self) -> Result<Option<ServingFile<T>>, PublishError> {
        if let Some(own) = self.record().await? {
            return Ok(Some(own));
        }
        let request = R2InventoryRequest::new(Some(&self.root), None)?;
        let objects = self.storage.inventory_audit(request).await?;
        let own = format!("{}.json", self.kind.name);
        let Some(key) = newest_record_key(objects.objects(), |name| name == own) else {
            return Ok(None);
        };
        tracing::warn!(scope = %self.prefix, taken = %key, "no file of this scope yet: another scope's is served until the lane writes it");
        self.record_at(&key).await
    }

    /// The names snapshot a task's engine starts from: the scope's own of its release; else, until the lane has
    /// written that release's, the scope's newest of another; else the newest of any scope. The scope comes before the
    /// release: one 시도 run by hand on the day of a new release must not stand for the nation. The engine moves an
    /// older release's snapshot to its own as it imports it, and refuses a newer one's.
    ///
    /// # Errors
    /// The store refuses, or the record does not read.
    pub async fn names_to_serve(&self) -> Result<Option<ServingFile<T>>, PublishError> {
        if let Some(own) = self.record().await? {
            return Ok(Some(own));
        }
        let request = R2InventoryRequest::new(Some(&self.root), None)?;
        let objects = self.storage.inventory_audit(request).await?;
        let Some(key) = names_record_key(objects.objects(), &self.prefix) else {
            return Ok(None);
        };
        tracing::warn!(scope = %self.prefix, taken = %key, "no names snapshot of this scope and engine release yet: another is served until the lane writes it");
        self.record_at(&key).await
    }

    async fn record_at<R: DeserializeOwned>(&self, key: &str) -> Result<Option<R>, PublishError> {
        if !self.storage.object_exists(key).await? {
            return Ok(None);
        }
        serde_json::from_slice(&self.storage.get_object_bytes(key).await?)
            .map(Some)
            .map_err(|error| refused(format!("{key} is not a serving file's record: {error}")))
    }

    /// Leaves the file at `path` and then its record, which replaces `held`; deletes the file two records back, which
    /// no task reads any more. Returns the file's key.
    ///
    /// # Errors
    /// The file cannot be read, or the store refuses.
    pub async fn publish(
        &self,
        path: &Path,
        about: T,
        held: Option<&ServingFile<T>>,
    ) -> Result<String, PublishError> {
        let (record, stale) = self.put(&self.kind.name, path, about, held).await?;
        self.leave_record(&record, &path.with_extension("json"))
            .await?;
        self.retire(stale.into_iter().collect()).await?;
        Ok(record.key)
    }

    /// Leaves the files of `moved` (a part's name, its file, what is said about it) and then the record of every part:
    /// those and the ones `kept` holds as they were. Deletes the files two records back, those of a part that was in
    /// neither then too.
    ///
    /// # Errors
    /// A file cannot be read, or the store refuses.
    pub async fn publish_parts(
        &self,
        moved: Vec<(String, PathBuf, T)>,
        kept: BTreeMap<String, ServingFile<T>>,
        held: Option<&ServingParts<T>>,
        record_at: &Path,
    ) -> Result<(), PublishError> {
        let mut record = ServingParts {
            parts: kept,
            retired: Vec::new(),
        };
        let mut stale = Vec::new();
        for (part, path, about) in moved {
            let before = held.and_then(|held| held.parts.get(&part));
            let name = format!("{}-{part}", self.kind.name);
            let (file, gone) = self.put(&name, &path, about, before).await?;
            stale.extend(gone);
            record.parts.insert(part, file);
        }
        if let Some(held) = held {
            stale.extend(record.retire_after(held));
        }
        self.leave_record(&record, record_at).await?;
        self.retire(stale).await
    }

    /// Leaves the file at `path` under `name`, and returns its record after `held` and the file no record names then.
    async fn put(
        &self,
        name: &str,
        path: &Path,
        about: T,
        held: Option<&ServingFile<T>>,
    ) -> Result<(ServingFile<T>, Option<String>), PublishError> {
        let sha256 = file_sha256(path)?;
        let key = format!("{}{name}-{sha256}.{}", self.prefix, self.kind.extension);
        let bytes = self.storage.put_file(&key, path).await?;
        let (previous, stale) = succession(held, &key);
        let stale = stale.filter(|stale| *stale != key);
        let record = ServingFile {
            key,
            sha256,
            bytes,
            previous,
            about,
        };
        Ok((record, stale))
    }

    async fn leave_record(
        &self,
        record: &(impl Serialize + Sync),
        at: &Path,
    ) -> Result<(), PublishError> {
        write_record(record, at)?;
        self.storage.put_file(&self.record_key(), at).await?;
        Ok(())
    }

    async fn retire(&self, stale: Vec<String>) -> Result<(), PublishError> {
        for key in stale {
            self.storage.delete_object(&key).await?;
        }
        Ok(())
    }

    /// Deletes every file of `kind` in the scope but those of the editions `kept` names, each by what follows the kind's
    /// name ([`ServingFileKind::edition_of`]). Returns how many.
    ///
    /// # Errors
    /// The store refuses.
    pub async fn keep_editions(
        &self,
        kind: &ServingFileKind,
        kept: &[String],
    ) -> Result<usize, PublishError> {
        let named = format!("{}{}", self.prefix, kind.name);
        let request = R2InventoryRequest::new(Some(&named), None)?;
        let objects = self.storage.inventory_audit(request).await?;
        let stale: Vec<String> = objects
            .objects()
            .iter()
            .filter(|object| {
                let file = object.key.strip_prefix(&self.prefix).unwrap_or_default();
                edition_in(&kind.name, file)
                    .is_some_and(|edition| !kept.iter().any(|kept| kept == edition))
            })
            .map(|object| object.key.clone())
            .collect();
        let count = stale.len();
        self.retire(stale).await?;
        Ok(count)
    }

    /// Takes the `parts` that `dir` does not hold yet; the ones it holds stay until [`settle_parts`].
    ///
    /// # Errors
    /// `dir` cannot be made, the store refuses, or the bytes are not the record's.
    pub async fn take_parts(
        &self,
        parts: &ServingParts<T>,
        dir: &Path,
    ) -> Result<(), PublishError> {
        std::fs::create_dir_all(dir)
            .map_err(|error| refused(format!("failed to make {}: {error}", dir.display())))?;
        for part in parts.parts.values() {
            let path = part_path(dir, part);
            if !path.exists() {
                self.take(part, &path).await?;
            }
        }
        Ok(())
    }

    /// Takes the file `record` names to `path`: downloaded aside and renamed, so no reader opens half a file.
    ///
    /// # Errors
    /// The store refuses, or the bytes are not the record's.
    pub async fn take(&self, record: &ServingFile<T>, path: &Path) -> Result<(), PublishError> {
        let aside = path.with_extension("next");
        let taken = self.take_aside(record, &aside, path).await;
        if taken.is_err() {
            // Half a file would fill the disk the service answers from.
            let _ = std::fs::remove_file(&aside);
        }
        taken
    }

    async fn take_aside(
        &self,
        record: &ServingFile<T>,
        aside: &Path,
        path: &Path,
    ) -> Result<(), PublishError> {
        let bytes = self.storage.get_file(&record.key, aside).await?;
        if bytes != record.bytes || file_sha256(aside)? != record.sha256 {
            return Err(refused(format!(
                "{} is not the file its record names",
                record.key
            )));
        }
        std::fs::rename(aside, path).map_err(|error| {
            refused(format!(
                "failed to move a serving file to {}: {error}",
                path.display()
            ))
        })
    }
}

/// Writes `record` at `path`: the lane's before it is uploaded, a task's beside the file it took.
///
/// # Errors
/// The file cannot be written.
pub fn write_record(record: &impl Serialize, path: &Path) -> Result<(), PublishError> {
    serde_json::to_vec(record)
        .map_err(std::io::Error::other)
        .and_then(|bytes| std::fs::write(path, bytes))
        .map_err(|error| refused(format!("failed to write {}: {error}", path.display())))
}

const fn refused(why: String) -> PublishError {
    PublishError::Infrastructure(why)
}

/// The key of the record written last among `objects`, of those whose file name `is_kind`.
fn newest_record_key(
    objects: &[R2InventoryObject],
    is_kind: impl Fn(&str) -> bool,
) -> Option<String> {
    objects
        .iter()
        .filter(|object| {
            let name = object.key.rsplit('/').next().unwrap_or_default();
            name.strip_suffix(".json").is_some() && is_kind(name)
        })
        .max_by(|a, b| a.last_modified.cmp(&b.last_modified))
        .map(|object| object.key.clone())
}

/// The lowercase hexadecimal sha256 of the file at `path`, read as a stream.
///
/// # Errors
///
/// Returns `PublishError` when the file cannot be read.
pub fn file_sha256(path: &Path) -> Result<String, PublishError> {
    let mut digest = Sha256::new();
    std::fs::File::open(path)
        .and_then(|mut file| std::io::copy(&mut file, &mut digest))
        .map_err(|error| refused(format!("failed to read {}: {error}", path.display())))?;
    Ok(format!("{:x}", digest.finalize()))
}

/// What a record naming `key` keeps after `held`: the file before it, and the one no record names any more.
fn succession<T>(held: Option<&ServingFile<T>>, key: &str) -> (Option<String>, Option<String>) {
    match held {
        Some(held) if held.key != key => (Some(held.key.clone()), held.previous.clone()),
        Some(held) => (held.previous.clone(), None),
        None => (None, None),
    }
}

impl<T> ServingFile<T> {
    /// The object it is and the one it took the place of.
    fn keys(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.key).chain(&self.previous)
    }
}

impl<T> ServingParts<T> {
    /// Takes the files of the parts only `held`, the record before, names as [`Self::retired`], and returns the ones it
    /// had retired: no task takes them now. A file this record names again is in neither.
    fn retire_after(&mut self, held: &Self) -> Vec<String> {
        let named: HashSet<&String> = self.parts.values().flat_map(ServingFile::keys).collect();
        let gone = held.parts.iter();
        let retired: Vec<String> = gone
            .filter(|(part, _)| !self.parts.contains_key(*part))
            .flat_map(|(_, file)| file.keys())
            .filter(|key| !named.contains(key))
            .cloned()
            .collect();
        let kept = |key: &&String| named.contains(key) || retired.contains(key);
        let stale = held.retired.iter().filter(|key| !kept(key)).cloned();
        let stale = stale.collect();
        self.retired = retired;
        stale
    }
}

/// The record of the names snapshot written last under `prefix`, else under any scope.
fn names_record_key(objects: &[R2InventoryObject], prefix: &str) -> Option<String> {
    let own: Vec<_> = objects
        .iter()
        .filter(|object| object.key.starts_with(prefix))
        .cloned()
        .collect();
    let names = |name: &str| name.starts_with(NAMES);
    newest_record_key(&own, names).or_else(|| newest_record_key(objects, names))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_says_which_edition_it_is_of() -> Result<(), PublishError> {
        let sha256 = "4".repeat(64);
        for (file, edition) in [
            ("parcels.json", Some("")),
            ("parcels-4fa0.duckdb", Some("")),
            (&*format!("parcels-{sha256}.duckdb"), Some("")),
            ("parcels-31.json", Some("-31")),
            (&*format!("parcels-31-{sha256}.duckdb"), Some("-31")),
            ("parcels-land-to-2097-4fa0.duckdb", Some("")),
            ("parcels-31-land-to-2097-4fa0.duckdb", Some("-31")),
            ("parcels", Some("")),
            ("parcels-31", Some("-31")),
            ("parcelsets.json", None),
            ("names-v9.9.9.json", None),
        ] {
            assert_eq!(edition_in("parcels", file), edition, "{file}");
        }
        let new = PARCEL_COPY.of_registry(31);
        assert_eq!(
            (&*new.name, new.edition_of(&PARCEL_COPY)),
            ("parcels-31", "-31")
        );
        assert_eq!(names_index("names", &new), "names-31");
        assert_eq!(names_index("names", &PARCEL_COPY), "names");
        assert_eq!(PARCEL_COPY.at(None)?.name, "parcels");
        for record in ["copies/all/parcels.json", "copies/all/parcels-31.json"] {
            let name = PARCEL_COPY.at(Some(record))?.name;
            assert_eq!(format!("copies/all/{name}.json"), record);
        }
        for other in [
            "copies/all/parcels-31-4fa0.duckdb",
            "copies/all/parcels-4fa0.json",
            "copies/all/names.json",
        ] {
            assert!(PARCEL_COPY.at(Some(other)).is_err(), "{other}");
        }
        Ok(())
    }

    #[test]
    fn a_snapshots_record_from_before_the_said_words_still_reads() -> serde_json::Result<()> {
        let before = r#"{"version_seq": 1, "snapshot_id": 2, "names": 3}"#;
        let mut about: NamesAbout = serde_json::from_str(before)?;
        assert!(about.said.is_empty());
        about.said = SaidNames::from([("가남".to_owned(), vec!["가라남도".to_owned()])]);
        let read: NamesAbout = serde_json::from_str(&serde_json::to_string(&about)?)?;
        assert_eq!(read.said, about.said);
        assert_eq!(read.said_by_index("names")["names"], about.said);
        Ok(())
    }

    #[test]
    fn a_volume_holds_the_copies_of_the_editions_kept() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let new = PARCEL_COPY.of_registry(31);
        let copy = |kind: &ServingFileKind| kind.file_as(&PARCEL_COPY, "parcels.duckdb");
        assert_eq!(copy(&PARCEL_COPY), "parcels.duckdb");
        assert_eq!(copy(&new), "parcels-31.duckdb");
        let years = DEAL_YEARS.of_registry(31);
        assert_eq!(
            years.file_as(&DEAL_YEARS, "deals-by-year"),
            "deals-by-year-31"
        );
        for file in [
            "parcels.duckdb",
            "parcels.json",
            "parcels.4fa0.next",
            "parcels-31.duckdb",
            "nearby.duckdb",
        ] {
            std::fs::write(dir.path().join(file), "")?;
        }
        for years in ["deals-by-year", "deals-by-year-31"] {
            std::fs::create_dir(dir.path().join(years))?;
            std::fs::write(dir.path().join(years).join("parts.json"), "")?;
        }
        let left = || -> std::io::Result<Vec<String>> {
            let mut left = std::fs::read_dir(dir.path())?
                .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
                .collect::<std::io::Result<Vec<_>>>()?;
            left.sort();
            Ok(left)
        };
        keep_editions_in(dir.path(), "parcels.duckdb", &["", "-31"])?;
        keep_editions_in(dir.path(), "deals-by-year", &["-31"])?;
        assert_eq!(left()?.len(), 6);
        keep_editions_in(dir.path(), "parcels.duckdb", &["-31"])?;
        assert_eq!(
            left()?,
            ["deals-by-year-31", "nearby.duckdb", "parcels-31.duckdb"]
        );
        Ok(())
    }

    #[test]
    fn a_new_file_keeps_the_one_before_and_retires_the_one_before_that() {
        let record = |key: &str, previous: Option<&str>| ServingFile {
            key: key.to_owned(),
            sha256: String::new(),
            bytes: 0,
            previous: previous.map(str::to_owned),
            about: (),
        };
        assert_eq!(succession::<()>(None, "c"), (None, None));
        assert_eq!(
            succession(Some(&record("b", Some("a"))), "c"),
            (Some("b".to_owned()), Some("a".to_owned()))
        );
        assert_eq!(
            succession(Some(&record("c", Some("b"))), "c"),
            (Some("b".to_owned()), None),
            "the same bytes again retire nothing"
        );
    }

    /// The years of a part that left are in another one: its files go with the record after the one it left.
    #[test]
    fn the_files_of_a_part_that_left_are_deleted_a_record_later() {
        let record = |parts: &[(&str, &str, Option<&str>)]| ServingParts {
            parts: parts
                .iter()
                .map(|(part, key, previous)| {
                    let file = ServingFile {
                        key: (*key).to_owned(),
                        sha256: String::new(),
                        bytes: 1,
                        previous: previous.map(str::to_owned),
                        about: (),
                    };
                    ((*part).to_owned(), file)
                })
                .collect(),
            retired: Vec::new(),
        };
        let by_year = record(&[("land-2097", "b", Some("a")), ("land-2098", "c", None)]);
        let mut together = record(&[("land-2098", "c", None), ("land-to-2097", "d", None)]);
        assert!(
            together.retire_after(&by_year).is_empty(),
            "a task may still take them"
        );
        assert_eq!(together.retired, ["b", "a"]);

        let mut next = record(&[("land-2098", "e", Some("c")), ("land-to-2097", "d", None)]);
        assert_eq!(next.retire_after(&together), ["b", "a"]);
        assert!(next.retired.is_empty());

        let mut back = record(&[("land-2097", "b", None), ("land-2098", "c", None)]);
        assert_eq!(
            back.retire_after(&together),
            ["a"],
            "a file named again stays"
        );
        assert_eq!(back.retired, ["d"]);
    }

    #[test]
    fn a_directory_holds_the_parts_settled_and_no_other() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = tempfile::tempdir()?;
        let part = |sha256: &str| ServingFile {
            key: format!("k-{sha256}"),
            sha256: sha256.to_owned(),
            bytes: 1,
            previous: None,
            about: (),
        };
        let mut parts = ServingParts {
            parts: BTreeMap::from([
                ("land-2098".to_owned(), part("a")),
                ("land-2099".to_owned(), part("b")),
            ]),
            retired: Vec::new(),
        };
        for sha256 in ["a", "b", "c"] {
            std::fs::write(part_path(dir.path(), &part(sha256)), sha256)?;
        }
        assert!(settled_parts::<()>(dir.path()).is_none());
        settle_parts(dir.path(), &parts)?;
        assert!(!part_path(dir.path(), &part("c")).exists());

        parts.parts.insert("land-2099".to_owned(), part("c"));
        std::fs::write(part_path(dir.path(), &part("c")), "c")?;
        settle_parts(dir.path(), &parts)?;
        let held = settled_parts::<()>(dir.path()).ok_or("no record")?;
        assert_eq!(held.edition(), "a c");
        let left: Vec<bool> = ["a", "b", "c"]
            .iter()
            .map(|sha256| part_path(dir.path(), &part(sha256)).exists())
            .collect();
        assert_eq!(left, [true, false, true]);
        Ok(())
    }

    #[test]
    fn the_newest_record_of_the_kind_is_the_one_written_last() {
        let object = |key: &str, at: &str| R2InventoryObject {
            key: key.to_owned(),
            size_bytes: 1,
            e_tag: None,
            last_modified: Some(at.to_owned()),
        };
        let held = [
            object("copies/98/parcels.json", "2099-01-02T00:00:00Z"),
            object("copies/99/parcels.json", "2099-01-03T00:00:00Z"),
            object("copies/98/names-v9.9.8.json", "2099-01-03T00:00:00Z"),
            object("copies/99/names-v9.9.9.json", "2099-01-04T00:00:00Z"),
            object("copies/99/names-v9.9.9-ab.snapshot", "2099-01-05T00:00:00Z"),
            object("copies/99/parcels-ab.duckdb", "2099-01-05T00:00:00Z"),
        ];
        assert_eq!(
            newest_record_key(&held, |name| name == "parcels.json").as_deref(),
            Some("copies/99/parcels.json")
        );
        assert_eq!(
            newest_record_key(&held[2..], |name| name == "parcels.json"),
            None
        );
        assert_eq!(
            names_record_key(&held, "copies/all/").as_deref(),
            Some("copies/99/names-v9.9.9.json"),
            "any release's, never the snapshot itself"
        );
        assert_eq!(
            names_record_key(&held, "copies/98/").as_deref(),
            Some("copies/98/names-v9.9.8.json"),
            "the scope's own release before, not another scope's newer one"
        );
    }

    #[test]
    fn a_snapshot_is_named_by_its_engine_s_release() -> Result<(), PublishError> {
        assert_eq!(
            names_snapshot("registry/engine:v9.9.9")?.name,
            "names-v9.9.9"
        );
        assert!(names_snapshot("registry/engine").is_err());
        Ok(())
    }

    #[test]
    fn a_record_reads_what_the_lane_wrote_before_the_layout_moved_here() -> serde_json::Result<()> {
        #[derive(Clone, Debug, Deserialize, Serialize)]
        struct About {
            parcels: usize,
        }
        let record: ServingFile<About> = serde_json::from_str(
            r#"{"key":"k","sha256":"s","bytes":3,"parcels":7,"heads":{"registry":1},"previous":null}"#,
        )?;
        assert_eq!((record.about.parcels, record.bytes), (7, 3));
        Ok(())
    }
}
