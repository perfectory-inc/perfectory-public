use chrono::DateTime;
use foundation_outbox::{FileObjectStorage, ObjectStorageService as _};

use super::*;
use crate::received::lines_of;

// Synthetic only: no real case numbers, PNUs or addresses (public repository).
const SOURCE: &str = "courtauctiongokr__synthetic_lines";

/// The writer of the source's objects, named as the court's are.
fn writer(storage: &FileObjectStorage) -> anyhow::Result<JsonLinesWriter<'_>> {
    let ledger = Ledger {
        source: SOURCE.to_owned(),
        storage,
        tables: None,
        rule: None,
        at: DateTime::UNIX_EPOCH,
    };
    JsonLinesWriter::new(ledger, "syntheticOperation", |number| {
        format!("synthetic-lines-part{:04}", number + 1)
    })
}

/// Each line, then a newline, into one gzip stream at the default level. An object is named by its bytes: written another
/// way, the same lines would be another object.
fn zipped(lines: &[String]) -> anyhow::Result<Vec<u8>> {
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    for line in lines {
        gzip.write_all(line.as_bytes())?;
        gzip.write_all(b"\n")?;
    }
    Ok(gzip.finish()?)
}

/// Lines shaped like the collectors' envelopes, long enough that the gzip stream spans many deflate blocks.
fn answers() -> Vec<String> {
    let answer = |n: usize| {
        json!({
            "operation": "syntheticOperation",
            "request": {"page": n, "key": format!("SYN-{n:05}")},
            "http_status": 200,
            "body": json!({"id": n, "name": format!("합성 {n}"), "note": "x".repeat(n % 97)}).to_string(),
        })
    };
    (0..2_000).map(|n| answer(n).to_string()).collect()
}

#[test]
fn the_contract_closes_an_object_after_a_positive_interval() -> anyhow::Result<()> {
    let contract: JsonValue = serde_json::from_str(CONTRACT_JSON)?;
    assert_eq!(contract["close_after_seconds"], close_after_seconds()?);
    Ok(())
}

#[tokio::test]
async fn the_same_lines_are_one_object_however_they_are_pushed() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let storage = FileObjectStorage::new(root.path())?;
    let lines = answers();
    let mut whole = writer(&storage)?;
    whole.push_group(&lines).await?;
    let whole = whole.finish().await?;
    let [object] = whole.as_slice() else {
        anyhow::bail!("{} objects", whole.len());
    };
    let bytes = zipped(&lines)?;
    assert_eq!(storage.read_object_bytes(&object.key).await?, bytes);
    assert_eq!(object.sha256, Sha256Hex::of(&bytes).as_str());
    assert!(object.new && object.bytes == bytes.len() as u64);
    assert_eq!(
        object.key,
        format!(
            "bronze/source={SOURCE}/operation=syntheticOperation/synthetic-lines-part0001--sha256-{}.gz",
            object.sha256
        )
    );

    // A run that is tried again pushes them one at a time: they stay in one object, which Bronze holds.
    let mut again = writer(&storage)?;
    for line in &lines {
        again.push_group(std::slice::from_ref(line)).await?;
    }
    let again = again.finish().await?;
    assert_eq!(again.len(), 1);
    assert!(!again[0].new && again[0].key == object.key);

    // An object of many answers is of no item.
    let came = lines_of(&storage, SOURCE).await?;
    assert_eq!(came.len(), 2);
    assert_eq!(came[0]["said"], json!({"operation": "syntheticOperation"}));
    assert!(came[0]["item"].is_null() && came[0]["now"].is_null());
    Ok(())
}

#[tokio::test]
async fn an_object_closes_at_the_first_group_boundary_after_its_interval_and_never_inside_a_group(
) -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let storage = FileObjectStorage::new(root.path())?;
    let mut writer = writer(&storage)?;
    // It has passed already: every group closes the object it went into.
    writer.close_after = Duration::ZERO;
    let search: Vec<String> = (0..500).map(|n| json!({"page": n}).to_string()).collect();
    let next = [json!({"page": "next"}).to_string()];
    writer.push_group(&search).await?;
    writer.push_group(&next).await?;
    let objects = writer.finish().await?;
    assert_eq!(objects.len(), 2);
    for (object, (part, lines)) in objects
        .iter()
        .zip([("part0001", search.as_slice()), ("part0002", &next)])
    {
        assert!(object.key.contains(&format!("/synthetic-lines-{part}--")));
        assert_eq!(
            storage.read_object_bytes(&object.key).await?,
            zipped(lines)?
        );
    }
    Ok(())
}

/// A case's 사건상세 says its other documents were asked: a run killed part way must not leave it without theirs.
#[tokio::test]
async fn objects_that_belong_together_close_together_in_their_order() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let storage = FileObjectStorage::new(root.path())?;
    let mut writers = [writer(&storage)?, writer(&storage)?, writer(&storage)?];
    for (writer, operation) in writers.iter_mut().zip(["first", "second", "last"]) {
        operation.clone_into(&mut writer.operation);
    }
    writers[2].close_after = Duration::ZERO;
    let (some, none) = (vec!["{}"], Vec::new());
    let early = [some.clone(), some.clone(), none.clone()];
    JsonLinesWriter::push_together(&mut writers, &early).await?;
    assert!(lines_of(&storage, SOURCE).await?.is_empty(), "none is due");
    // The last is due as soon as it holds a line, and takes with it what the others hold.
    JsonLinesWriter::push_together(&mut writers, &[none.clone(), none, some]).await?;
    let came = lines_of(&storage, SOURCE).await?;
    let operations: Vec<_> = came.iter().map(|line| &line["said"]["operation"]).collect();
    assert_eq!(operations, ["first", "second", "last"]);
    Ok(())
}

#[tokio::test]
async fn a_line_that_holds_a_newline_is_refused_and_nothing_pushed_is_no_object(
) -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let storage = FileObjectStorage::new(root.path())?;
    let refused = writer(&storage)?
        .push_group(&["{\"a\":1}\n{\"b\":2}"])
        .await;
    let refused = refused.err().context("refused")?;
    assert!(
        format!("{refused:#}").contains("holds a newline"),
        "{refused:#}"
    );

    let mut nothing = writer(&storage)?;
    nothing.push_group::<String>(&[]).await?;
    assert!(nothing.finish().await?.is_empty());
    assert!(lines_of(&storage, SOURCE).await?.is_empty());
    Ok(())
}
