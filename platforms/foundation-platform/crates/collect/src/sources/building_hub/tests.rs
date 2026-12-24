use foundation_outbox::FileObjectStorage;
use wiremock::{
    matchers::{body_string_contains, method, path},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::{
    bronze::Bronze,
    content_spool::SpoolDir,
    mode::releases::{receive, Spool},
    recording_ledger::RecordingLedger,
    seen::Seen,
    sources,
};

const LIST: &str = "/portal/opn/lps/idx-lgcpt-pvsn-srvc-list.do";
const DOWNLOAD: &str = "/cmm/fms/fileOpnDown.do";

/// One row of the list: the two codes of its task, the file's number and the month it stands for.
fn row(group: &str, task: &str, number: &str, month: &str) -> String {
    format!(
        r#"<li><p class="tagset danger">synthetic</p><p class="tit">synthetic file ({month})</p>
        <span class="detail">{month}</span>
        <button type="button" onclick="fnDownloadPop('{group}','{task}','{number}')">download</button></li>"#
    )
}

/// A site whose list is `rows`, and `source.yaml` asking it.
async fn site(rows: &[String]) -> anyhow::Result<(MockServer, Spec)> {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(LIST))
        .respond_with(ResponseTemplate::new(200).set_body_string(rows.concat()))
        // One list serves every dataset.
        .expect(1)
        .mount(&server)
        .await;
    let (mut spec, _) = sources::named("building-hub")?;
    spec.base_url = server.uri();
    Ok((server, spec))
}

#[tokio::test]
async fn a_file_lands_under_its_number_and_is_known_by_it() -> anyhow::Result<()> {
    let (server, spec) = site(&[
        row("03", "0303", "OPN9001", "2099-01"),
        row("03", "0303", "OPN9002", "2099-02"),
        row("01", "0101", "OPN9003", "2099-02"),
    ])
    .await?;
    for (number, bytes) in [("OPN9001", "first"), ("OPN9002", "second")] {
        Mock::given(method("POST"))
            .and(path(DOWNLOAD))
            .and(body_string_contains(number))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header(
                        "content-disposition",
                        "attachment; filename=\"SYNTHETIC.zip\"",
                    )
                    .set_body_raw(format!("PK\x03\x04{bytes}"), "application/zip"),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    let titles = &spec.datasets["building_register_main"];
    let root = tempfile::tempdir()?;
    let storage = FileObjectStorage::new(root.path().join("store"))?;
    let ledger = RecordingLedger::default();
    let spool = Spool {
        // The file never waits on the disk, which has no room.
        dir: SpoolDir::with_free_bytes(&root.path().join("spool"), |_| Ok(0))?,
        storage: &storage,
    };
    let at = chrono::DateTime::parse_from_rfc3339("2099-02-02T03:04:05Z")?.to_utc();
    let mut out = Bronze::new(
        &spec,
        titles,
        Seen::nothing("hubgokr__building_register_main"),
        &ledger,
        &storage,
        at,
    );
    let from = Site::of(&spec)?;
    let files = from.list(titles).await?;
    assert_eq!(
        files.iter().map(Listed::release).collect::<Vec<_>>(),
        ["OPN9001", "OPN9002"]
    );
    assert_eq!(
        from.list(&spec.datasets["building_permit_basis_outline"])
            .await?
            .len(),
        1
    );
    assert!(receive(&files, &from, &spool, &mut out).await?.is_empty());
    assert!(files.iter().all(|file| file.held(&out.seen).is_some()));

    let mut objects = ledger.objects()?;
    objects.sort_by(|a, b| a.object_key.as_str().cmp(b.object_key.as_str()));
    let landed = |index: usize| -> anyhow::Result<_> {
        let object = &objects[index];
        let key = object.object_key.as_str();
        Ok((
            key.to_owned(),
            object.provider_file_id.clone(),
            object.snapshot_period.clone(),
            std::fs::read(root.path().join("store").join(key))?,
        ))
    };
    assert_eq!(objects.len(), 2);
    assert_eq!(
        landed(0)?,
        (
            "bronze/source=hubgokr__building_register_main/OPN9001.zip".to_owned(),
            Some("OPN9001".to_owned()),
            Some("2099-01".to_owned()),
            b"PK\x03\x04first".to_vec()
        )
    );
    assert!(landed(1)?.0.ends_with("/OPN9002.zip"));
    Ok(())
}

#[tokio::test]
async fn a_task_nobody_takes_and_a_dataset_without_a_file_stop_the_list() -> anyhow::Result<()> {
    let (_server, spec) = site(&[row("03", "0303", "OPN9001", "2099-01")]).await?;
    let from = Site::of(&spec)?;
    let why = |listed: anyhow::Result<Vec<Listed>>| {
        listed
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default()
    };
    let gone = why(from.list(&spec.datasets["building_register_master"]).await);
    assert!(
        gone.contains("no file of building_register_master"),
        "{gone}"
    );

    let (_server, spec) = site(&[
        row("03", "0303", "OPN9001", "2099-01"),
        row("05", "0501", "OPN9002", "2099-01"),
    ])
    .await?;
    let from = Site::of(&spec)?;
    let new = why(from.list(&spec.datasets["building_register_main"]).await);
    assert!(new.contains("05-0501"), "{new}");
    Ok(())
}
