//! What the document reader read of each file, kept beside the file so that no file is read twice: what the two lanes
//! that run it share.
//!
//! The reader (`document_text/reading.py`) asks what was read before it reads, and leaves what it read now in a folder.
//! A batch brings the one and takes the other away. So a raised version of a lane's rules asks the same answers again and
//! costs no reading, and a raised [`TOOLS`] finds none and reads every file. Where the pages cut out of a file are stored
//! is in neither version: a cut whose file is not there any more is not given to the reader, which cuts it again.
//!
//! It is what people's papers say. It is stored where the edge serves nothing from, and no error or summary holds any of it.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, ensure, Context};
use collect::media_store::{put_once_as, store_document};
use foundation_outbox::{
    object_storage::R2InventoryRequest, ObjectStorageService, R2ObjectStorage,
};
use foundation_shared_kernel::{
    document_key, kept_of, words_key, MediaFormat, ObjectKeyPrefix, Sha256Hex,
};
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde::Deserialize;

/// The version of what a file is read with: the image's tools (PDFium, pdfplumber, Tesseract, LibreOffice, Ghostscript and
/// the model of names) and the reader's modules that ask them (named in `reading.py`). Raised when one of them would
/// answer otherwise; a changed rule leaves it.
macro_rules! tools {
    () => {
        "words.v1"
    };
}
pub(crate) const TOOLS: &str = tools!();

/// The version a lane's rows are made by: its rules', and that of what they ask.
macro_rules! rules_and_tools {
    ($rules:literal) => {
        concat!($rules, "+", $crate::document_words::tools!())
    };
}
pub(crate) use {rules_and_tools, tools};

/// How many files' words are brought at once.
const AT_ONCE: usize = 16;

/// Of what was kept, the part that is told apart here: the files cut out of a paper.
#[derive(Deserialize)]
struct Said {
    cuts: BTreeMap<String, Option<Cut>>,
}

#[derive(Deserialize)]
struct Cut {
    sha256: String,
}

/// The words of a batch's files in a folder of its own, as the reader finds and leaves them.
pub(crate) struct Words<'a> {
    folder: PathBuf,
    prefix: &'a ObjectKeyPrefix,
}

impl<'a> Words<'a> {
    /// What was kept of `files` by these [`TOOLS`], brought to `folder` with the key pair that reads; the one that writes
    /// says which cuts stand among the documents.
    pub(crate) async fn bring(
        folder: PathBuf,
        prefix: &'a ObjectKeyPrefix,
        files: BTreeSet<String>,
        reader: &R2ObjectStorage,
        storage: &dyn ObjectStorageService,
    ) -> anyhow::Result<Self> {
        let brought = Self { folder, prefix };
        std::fs::create_dir_all(&brought.folder)?;
        let words = &brought;
        stream::iter(files)
            .map(|file| async move { words.bring_one(&file, reader, storage).await })
            .buffer_unordered(AT_ONCE)
            .try_collect::<()>()
            .await?;
        Ok(brought)
    }

    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    async fn bring_one(
        &self,
        file: &str,
        reader: &R2ObjectStorage,
        storage: &dyn ObjectStorageService,
    ) -> anyhow::Result<()> {
        // Every format's words stand in one place.
        let words = kept_of(self.prefix, &Sha256Hex::parse(file)?, MediaFormat::Pdf)?.words;
        let listed = reader
            .inventory_audit(R2InventoryRequest::new(
                Some(&format!("{words}{TOOLS}/")),
                None,
            )?)
            .await
            .with_context(|| format!("what was read of {file} could not be listed"))?;
        let mut said = Vec::new();
        for object in listed.objects() {
            said.push(reader.get_object_bytes(&object.key).await?);
        }
        self.hold(file, &said, storage).await
    }

    /// Lays what was kept of `file` down for the reader, and with it the cuts that stand among the documents.
    async fn hold(
        &self,
        file: &str,
        said: &[Vec<u8>],
        storage: &dyn ObjectStorageService,
    ) -> anyhow::Result<()> {
        if said.is_empty() {
            return Ok(());
        }
        let folder = self.folder.join("known").join(file);
        std::fs::create_dir_all(&folder)?;
        let mut standing = BTreeSet::new();
        for (at, said) in said.iter().enumerate() {
            // The parser's own error would quote what was read.
            let of: Said = serde_json::from_slice(said)
                .map_err(|_| anyhow!("what was read of {file} is not in the reader's form"))?;
            for cut in of.cuts.into_values().flatten() {
                if stands(&cut.sha256, self.prefix, storage).await? {
                    standing.insert(cut.sha256);
                }
            }
            std::fs::write(folder.join(format!("{at}.json")), said)?;
        }
        let standing: Vec<String> = standing.into_iter().collect();
        std::fs::write(folder.join("standing"), standing.join("\n"))?;
        Ok(())
    }

    /// Keeps what the reader read now, each time it read one as an object of its own, and removes the folder.
    pub(crate) async fn keep(self, storage: &dyn ObjectStorageService) -> anyhow::Result<()> {
        for file in entries(&self.folder.join("new"))? {
            let hash = name(&file).and_then(|name| Ok(Sha256Hex::parse(name)?))?;
            for said in entries(&file)? {
                let bytes = std::fs::read(&said)?;
                let digest = Sha256Hex::of(&bytes);
                ensure!(
                    name(&said)?.strip_suffix(".json") == Some(digest.as_str()),
                    "what was read of {} is not what its name says",
                    hash.as_str()
                );
                let key = words_key(self.prefix, &hash, TOOLS, &digest)?;
                put_once_as(storage, &key, bytes, "application/json", &digest).await?;
            }
        }
        std::fs::remove_dir_all(&self.folder)?;
        Ok(())
    }
}

fn entries(folder: &Path) -> anyhow::Result<Vec<PathBuf>> {
    match std::fs::read_dir(folder) {
        Ok(entries) => entries.map(|entry| Ok(entry?.path())).collect(),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

fn name(path: &Path) -> anyhow::Result<&str> {
    path.file_name()
        .and_then(|name| name.to_str())
        .context("the reader left a file without a name")
}

/// Whether the cut `sha256` is where the edge serves documents from.
async fn stands(
    sha256: &str,
    prefix: &ObjectKeyPrefix,
    storage: &dyn ObjectStorageService,
) -> anyhow::Result<bool> {
    let key = document_key(prefix, &Sha256Hex::parse(sha256)?)?;
    Ok(storage.read_object_sha256(key.as_str()).await?.is_some())
}

/// Stores the cut `sha256` a reader's line names where the edge serves documents from: out of `folder` when it was cut
/// now, and one known from before has to stand there.
pub(crate) async fn store_cut(
    sha256: &str,
    folder: &Path,
    prefix: &ObjectKeyPrefix,
    storage: &dyn ObjectStorageService,
) -> anyhow::Result<()> {
    let path = folder.join(format!("{sha256}.{}", MediaFormat::Pdf.extension()));
    match std::fs::read(&path) {
        Ok(bytes) => store_document(sha256, bytes, prefix, storage).await,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            ensure!(
                stands(sha256, prefix, storage).await?,
                "the pages {sha256} were not cut out now and are not among the documents"
            );
            Ok(())
        }
        Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use foundation_outbox::object_storage::FileObjectStorage;
    use serde_json::Value as JsonValue;

    use super::*;

    const PAPER: &[u8] = b"%PDF-1.7 a paper";

    /// What the reader leaves of the paper: one answer, and a cut of it.
    fn left(words: &Words<'_>, answer: &str, cut: &str) -> anyhow::Result<Vec<u8>> {
        let said = serde_json::json!({
            "answers": { "texts": [answer] },
            "cuts": { "1": { "sha256": cut, "size_bytes": 3 }, "2": null },
        })
        .to_string()
        .into_bytes();
        let folder = words.folder.join("new").join(Sha256Hex::of(PAPER).as_str());
        std::fs::create_dir_all(&folder)?;
        let name = format!("{}.json", Sha256Hex::of(&said).as_str());
        std::fs::write(folder.join(name), &said)?;
        Ok(said)
    }

    fn stored(store: &Path, hash: &Sha256Hex) -> anyhow::Result<Vec<String>> {
        let folder = format!("media/received/words/{}/{TOOLS}", hash.as_str());
        let mut names = entries(&store.join(folder))?
            .iter()
            .map(|path| Ok(name(path)?.to_owned()))
            .collect::<anyhow::Result<Vec<String>>>()?;
        names.sort();
        Ok(names)
    }

    #[tokio::test]
    async fn what_was_read_is_added_beside_the_file_and_never_changed() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let store = root.path().join("store");
        let storage = FileObjectStorage::new(&store)?;
        let prefix = ObjectKeyPrefix::parse("media")?;
        let hash = Sha256Hex::of(PAPER);
        for (batch, count) in [("one", 1), ("one", 1), ("two", 2)] {
            let words = Words {
                folder: root.path().join("words"),
                prefix: &prefix,
            };
            left(&words, batch, hash.as_str())?;
            words.keep(&storage).await?;
            assert_eq!(stored(&store, &hash)?.len(), count, "{batch}");
            assert!(!root.path().join("words").exists());
        }
        let words = kept_of(&prefix, &hash, MediaFormat::Pdf)?.words;
        for name in stored(&store, &hash)? {
            assert!(store.join(format!("{words}{TOOLS}/{name}")).is_file());
        }
        // Another version's are another place, so a raised one finds nothing and every file is read.
        let said = Sha256Hex::of(b"said");
        assert!(!words_key(&prefix, &hash, "words.v0", &said)?
            .as_str()
            .starts_with(&format!("{words}{TOOLS}/")));
        Ok(())
    }

    #[tokio::test]
    async fn a_cut_is_known_only_while_its_file_stands() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let storage = FileObjectStorage::new(root.path().join("store"))?;
        let prefix = ObjectKeyPrefix::parse("media")?;
        let bytes = b"%PDF-1.7 its pages";
        let cut = Sha256Hex::of(bytes);
        let words = Words {
            folder: root.path().join("words"),
            prefix: &prefix,
        };
        let said = vec![left(&words, "one", cut.as_str())?];
        let file = Sha256Hex::of(PAPER);
        let known = words.folder.join("known").join(file.as_str());
        words.hold(file.as_str(), &said, &storage).await?;
        assert_eq!(std::fs::read_to_string(known.join("standing"))?, "");
        assert!(store_cut(cut.as_str(), root.path(), &prefix, &storage)
            .await
            .is_err());
        std::fs::write(
            root.path().join(format!("{}.pdf", cut.as_str())),
            bytes.as_slice(),
        )?;
        store_cut(cut.as_str(), root.path(), &prefix, &storage).await?;
        words.hold(file.as_str(), &said, &storage).await?;
        assert_eq!(
            std::fs::read_to_string(known.join("standing"))?,
            cut.as_str()
        );
        assert_eq!(std::fs::read(known.join("0.json"))?, said[0]);
        // It is not in the folder of a later batch, and need not be.
        store_cut(cut.as_str(), &root.path().join("none"), &prefix, &storage).await
    }

    #[tokio::test]
    async fn no_error_holds_what_was_read() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let storage = FileObjectStorage::new(root.path().join("store"))?;
        let prefix = ObjectKeyPrefix::parse("media")?;
        let words = Words {
            folder: root.path().join("words"),
            prefix: &prefix,
        };
        let said = r#"{"answers": {}, "cuts": {"1": "홍길동"}}"#;
        let error = words
            .hold(
                Sha256Hex::of(PAPER).as_str(),
                &[said.as_bytes().to_vec()],
                &storage,
            )
            .await
            .expect_err("a cut is no text");
        assert!(!format!("{error:?}").contains("홍길동"));
        Ok(())
    }

    #[test]
    fn the_lanes_that_read_may_bring_and_keep_words_and_write_nothing_received(
    ) -> anyhow::Result<()> {
        let contract: JsonValue = serde_json::from_slice(&std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/aws-platform.contract.json"),
        )?)?;
        let words = kept_of(
            &ObjectKeyPrefix::parse("media")?,
            &Sha256Hex::of(PAPER),
            MediaFormat::Pdf,
        )?;
        let lanes = contract["collect"]["lanes"]
            .as_object()
            .context("the contract names no lane")?;
        let may = |lane: &JsonValue, how: &str, key: &str| {
            lane[how]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(JsonValue::as_str)
                .any(|prefix| key.starts_with(prefix))
        };
        for how in ["read_prefixes", "write_prefixes"] {
            for name in ["complex_document_facts", "media_paper_check"] {
                assert!(may(&lanes[name], how, &words.words), "{name} {how}");
            }
        }
        // What was received is no reader's to write.
        for name in ["complex_document_facts", "media_paper_check"] {
            assert!(!may(
                &lanes[name],
                "write_prefixes",
                words.received.as_str()
            ));
        }
        Ok(())
    }
}
