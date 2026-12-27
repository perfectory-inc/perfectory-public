//! A file a service answers from, left by a lane in the work store: one per scope, named by its digest, and a
//! record that names the newest. The lane publishes, the service's tasks take, and both read the layout here.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
    ffi::OsString,
    marker::PhantomData,
    path::{Path, PathBuf},
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{R2InventoryObject, R2InventoryRequest, R2ObjectStorage, WorkStoreSettings};
use crate::errors::PublishError;

/// What a kind of serving file is called: its record is `<name>.json`, its object `<name>-<sha256>.<extension>`.
#[derive(Clone, Debug)]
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
fn file_sha256(path: &Path) -> Result<String, PublishError> {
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
