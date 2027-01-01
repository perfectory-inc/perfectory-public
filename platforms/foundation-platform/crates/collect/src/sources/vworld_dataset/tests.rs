use foundation_outbox::FileObjectStorage;
use foundation_publisher_core::provider_outcome::is_stop;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::{
    bronze::Bronze,
    content_spool::{SpoolDir, SPOOL_MIN_FREE_BYTES},
    mode::releases::{self, receive, Spool},
    recording_ledger::RecordingLedger,
    seen::Seen,
    sources,
    spec::Mode,
};

const LIST: &str = "/dtmk/dtmk_ntads_s002.do";
const DOWNLOAD: &str = "/dtmk/downloadResourceFile.do";

/// One row of the page: a file number, its name, its size in KiB, the month it stands for and the day it was uploaded.
fn row(number: &str, name: &str, kib: u64, month: &str, day: &str) -> String {
    format!(
        r#"<li><div class="check only"><input type="checkbox" id="chkDs" name="chkDs" value="{number}"></div>
        <div class="item row"><div class="less"><div class="format"><span class="shp">SHP</span></div><div class="tit min">{name}</div></div>
        <div class="txt"><span>size<em>1</em>MB</span><span>kind<em>data</em></span><span>base<em>{month}</em></span><span>updated<em>{day}</em></span></div></div>
        <div class="btns"><button type="button" onClick="listFnc.download('30001', '{number}', '{kib}' );">download</button></div></li>"#
    )
}

async fn page(site: &MockServer, rows: &[String]) {
    Mock::given(method("GET"))
        .and(path(LIST))
        .and(query_param("svcCde", "MK"))
        .and(query_param("dsId", "30253"))
        .respond_with(ResponseTemplate::new(200).set_body_string(format!(
            r#"<html><div class="count"><span>Total <b>{}</b></span> <b>1</b> / 1 page</div><ul>{}</ul></html>"#,
            rows.len(),
            rows.concat()
        )))
        .mount(site)
        .await;
}

async fn file(site: &MockServer, number: &str, bytes: &[u8]) {
    Mock::given(method("GET"))
        .and(path(DOWNLOAD))
        .and(query_param("ds_id", "30001"))
        .and(query_param("fileNo", number))
        .respond_with(ResponseTemplate::new(200).set_body_raw(bytes.to_vec(), "application/zip"))
        .mount(site)
        .await;
}

/// The site at `server`, its session open.
fn signed_in(spec: &Spec, server: &MockServer) -> anyhow::Result<Site> {
    let mut site = Site {
        base_url: server.uri(),
        user_agent: spec.user_agent.clone(),
        names: BTreeMap::new(),
        session: OnceCell::new(),
    };
    site.session = OnceCell::new_with(Some(site.client(Some("JSESSIONID=synthetic".to_owned()))?));
    Ok(site)
}

fn room(_: &std::path::Path) -> anyhow::Result<u64> {
    Ok(SPOOL_MIN_FREE_BYTES * 2)
}

#[tokio::test]
async fn a_file_uploaded_again_under_its_number_lands_beside_the_one_before() -> anyhow::Result<()>
{
    let (spec, _) = sources::named("vworld-dataset")?;
    let dataset = &spec.datasets["boundary_sido"];
    let root = tempfile::tempdir()?;
    let storage = FileObjectStorage::new(root.path().join("store"))?;
    let ledger = RecordingLedger::default();
    let spool = Spool {
        dir: SpoolDir::with_free_bytes(&root.path().join("spool"), room)?,
        storage: &storage,
    };
    let at = chrono::DateTime::parse_from_rfc3339("2099-02-02T03:04:05Z")?.to_utc();
    let mut out = Bronze::new(
        &spec,
        dataset,
        Seen::nothing("vworldkr__boundary_sido"),
        &ledger,
        &storage,
        at,
    );
    let editions: [(&str, &[u8]); 2] = [
        ("2099-01-10", b"PK\x03\x04first"),
        ("2099-02-01", b"PK\x03\x04second"),
    ];
    for (day, bytes) in editions {
        let site = MockServer::start().await;
        page(
            &site,
            &[
                row("9001", "SYNTHETIC_99.zip", 1, "2099-01", day),
                // Listed, and answered with nothing: it fails alone.
                row("9002", "SYNTHETIC_98.zip", 1, "-", day),
            ],
        )
        .await;
        file(&site, "9001", bytes).await;
        let from = signed_in(&spec, &site)?;
        let files = releases::listed(&from, dataset).await?;
        assert_eq!(
            files[0].release(),
            format!("30001-9001-{}", day.replace('-', ""))
        );
        assert!(files[0].held(&out.seen).is_none());
        let failed = receive(&files, &from, &spool, &mut out).await?;
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].0, files[1].release());
        assert!(files[0].held(&out.seen).is_some());
    }
    assert_eq!(out.landed(), 2);

    let objects = ledger.objects()?;
    let checksums = editions.map(|(_, bytes)| {
        crate::bulk_streaming_bronze::sha256_hex(&<sha2::Sha256 as sha2::Digest>::digest(bytes))
    });
    for ((object, (day, bytes)), checksum) in objects.iter().zip(editions).zip(&checksums) {
        let key = object.object_key.as_str();
        assert!(
            key.starts_with("bronze/source=vworldkr__boundary_sido/")
                && key.ends_with(&format!("30001-9001--sha256-{checksum}.zip")),
            "{key}"
        );
        assert_eq!(object.provider_file_id.as_deref(), Some("30001-9001"));
        assert_eq!(
            object
                .provider_updated_at
                .map(|day| day.to_string())
                .as_deref(),
            Some(day)
        );
        assert_eq!(std::fs::read(root.path().join("store").join(key))?, bytes);
    }
    // The spool keeps nothing.
    assert_eq!(std::fs::read_dir(root.path().join("spool"))?.count(), 0);
    Ok(())
}

#[tokio::test]
async fn a_name_the_contract_does_not_know_stops_the_list() -> anyhow::Result<()> {
    let (spec, _) = sources::named("vworld-dataset")?;
    let site = MockServer::start().await;
    page(
        &site,
        &[row("9001", "SOMETHING_NEW.txt", 1, "-", "2099-01-10")],
    )
    .await;
    let dataset = &spec.datasets["boundary_sido"];
    let mut from = signed_in(&spec, &site)?;
    assert_eq!(releases::listed(&from, dataset).await?.len(), 1);
    let names = known_names(PNU_CHANGE_CONTRACT)?;
    assert_eq!(names.len(), 2);
    from.names = BTreeMap::from([("boundary_sido", names)]);
    let error = releases::listed(&from, dataset)
        .await
        .err()
        .map(|error| error.to_string());
    assert!(error.is_some_and(|error| error.contains("SOMETHING_NEW")));
    Ok(())
}

#[tokio::test]
async fn of_the_past_files_only_the_yearly_tables_are_received() -> anyhow::Result<()> {
    let (spec, _) = sources::named("vworld-dataset")?;
    let mut dataset = spec.datasets["boundary_sido"].clone();
    let Mode::Releases(prices) = &spec.datasets["land_individual_price"].mode else {
        anyhow::bail!("not received by its releases");
    };
    let Mode::Releases(page_of) = &mut dataset.mode else {
        anyhow::bail!("not received by its releases");
    };
    page_of.past.clone_from(&prices.past);
    page_of.past.as_mut().context("no past")?.only = vec![
        "^CSV 전체데이터 [0-9]{4}-12-31$".to_owned(),
        "^CSV 전체데이터 2024-08-02$".to_owned(),
    ];
    page_of.listed_from.clone_from(&prices.listed_from);
    let site = MockServer::start().await;
    let map = |number, edition| row(number, "SYNTHETIC.zip", 1, edition, "2099-01-10");
    let table = |number, edition| {
        map(number, edition)
            .replace("<span class=\"shp\">SHP<", "<span class=\"csv\">CSV<")
            .replace("<em>data</em>", "<em>전체데이터</em>")
    };
    page(
        &site,
        &[
            table("1", "1990-12-31"),
            table("2", "2019-11-26"),
            table("3", "2024-08-02"),
            map("4", "1990-12-31"),
            // From here on, as before: whatever is listed, one without a day too.
            map("5", "2026-02-10"),
            map("6", "-"),
        ],
    )
    .await;
    let files = releases::listed(&signed_in(&spec, &site)?, &dataset).await?;
    let numbers: Vec<_> = files.iter().map(|file| file.id.as_str()).collect();
    assert_eq!(numbers, ["30001-1", "30001-3", "30001-5", "30001-6"]);
    // Of a dataset in two formats, the one named.
    if let Mode::Releases(page_of) = &mut dataset.mode {
        page_of.format = Some("CSV".to_owned());
    }
    let files = releases::listed(&signed_in(&spec, &site)?, &dataset).await?;
    let numbers: Vec<_> = files.iter().map(|file| file.id.as_str()).collect();
    assert_eq!(numbers, ["30001-1", "30001-3"]);

    // One whose every file waits for a decision receives none of a page that lists them; a page that lists none failed.
    if let Mode::Releases(page_of) = &mut dataset.mode {
        let past = page_of.past.as_mut().context("no past")?;
        past.before = "9999-12-31".parse()?;
        past.only.clear();
    }
    let from = signed_in(&spec, &site)?;
    assert!(releases::listed(&from, &dataset).await?.is_empty());
    site.reset().await;
    page(&site, &[]).await;
    let nothing = releases::listed(&signed_in(&spec, &site)?, &dataset).await;
    assert!(nothing.is_err_and(|error| is_stop(&error)));
    Ok(())
}

#[test]
fn every_dataset_is_received_by_its_releases() -> anyhow::Result<()> {
    let (spec, make) = sources::named("vworld-dataset")?;
    make.catalogue(&spec)?;
    assert!(spec.releases.is_some());
    for dataset in spec.datasets.values() {
        if let Some(past) = &dataset.releases()?.past {
            PastFiles::of(past)?;
        }
    }
    Ok(())
}
