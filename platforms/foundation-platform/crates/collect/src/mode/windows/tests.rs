use chrono::{DateTime, Utc};
use foundation_outbox::FileObjectStorage;
use serde_json::json;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::{
    received::lines_of,
    seen::Seen,
    sources::{
        self,
        juso::{
            tests::{file, record},
            Changes,
        },
    },
    spec::{Mode, Spec},
};

/// 03:04 on 2099-01-26 in Korea: the last day whose files are made is the 25th.
const NOW: &str = "2099-01-25T18:04:05Z";

struct Rig {
    site: MockServer,
    spec: Spec,
    storage: FileObjectStorage,
    _root: tempfile::TempDir,
}

impl Rig {
    async fn new() -> anyhow::Result<Self> {
        let root = tempfile::tempdir()?;
        let mut spec = sources::named("juso-electronic-map-bulk")?.0;
        spec.windows.as_mut().context("windows")?.first_day = "2099-01-01".parse()?;
        Ok(Self {
            site: MockServer::start().await,
            spec,
            storage: FileObjectStorage::new(root.path())?,
            _root: root,
        })
    }

    fn first_day_of(&mut self, slug: &str, day: &str) -> anyhow::Result<()> {
        let dataset = self.spec.datasets.get_mut(slug).context("dataset")?;
        let Mode::Windows(asked) = &mut dataset.mode else {
            anyhow::bail!("{slug} is not asked by the day")
        };
        asked.first_day = Some(day.parse()?);
        Ok(())
    }

    /// What the provider answers for `code` from the day `from` on, asked `times` times.
    async fn serve(&self, code: &str, from: &str, body: Vec<u8>, times: u64) {
        Mock::given(method("GET"))
            .and(path("/updateInfo.do"))
            .and(query_param("app_key", "the-key"))
            .and(query_param("cntc_cd", code))
            .and(query_param("req_dt", from))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
            .expect(times)
            .mount(&self.site)
            .await;
    }

    fn out(&self, slug: &str, seen: Seen) -> anyhow::Result<(&Windows, Bronze<'_>)> {
        let dataset = &self.spec.datasets[slug];
        let at: DateTime<Utc> = NOW.parse()?;
        let out = Bronze::new(&self.spec, dataset, seen, &self.storage, at)?;
        Ok((dataset.windows()?, out))
    }

    async fn walk(&self, outs: &mut [(&Windows, Bronze<'_>)]) -> anyhow::Result<Failed> {
        let rules = self.spec.windows()?;
        let feed = Changes::new(rules, "the-key");
        let http = Http::new(&self.spec, &self.site.uri())?;
        Ok(walk(&feed, rules, &http, outs).await)
    }
}

/// The provider's one file was kept under every name of what is in it.
#[test]
fn a_file_two_datasets_would_keep_is_refused() -> anyhow::Result<()> {
    Spec::of(sources::juso::SOURCE)?;
    let twice = sources::juso::SOURCE.replace("300002", "300001");
    assert!(Spec::of(&twice).is_err());
    Ok(())
}

/// A day the provider made no file of.
fn none(code: &str) -> Vec<u8> {
    record("20990101", "", 0, "E1001", code)
}

#[tokio::test]
async fn a_code_goes_on_after_the_last_day_asked() -> anyhow::Result<()> {
    let rig = Rig::new().await?;
    rig.serve("300001", "20990101", none("300001"), 1).await;
    let made = file("20990112", "300001", b"PK\x03\x04one");
    rig.serve("300001", "20990111", made, 1).await;
    rig.serve("300001", "20990121", none("300001"), 1).await;
    let mut outs = [rig.out("building", Seen::default())?];
    assert!(rig.walk(&mut outs).await?.is_empty());
    assert_eq!(outs[0].1.landed(), 1);
    let asked = outs[0].1.seen.get("asked-until-D");
    assert_eq!(asked, Some("2099-01-25"));
    // The site would refuse a fourth ask: the same day owes nothing more.
    assert!(rig.walk(&mut outs).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn without_the_note_it_goes_on_from_the_newest_file_and_lands_none_twice(
) -> anyhow::Result<()> {
    let rig = Rig::new().await?;
    let mut seen = Seen::default();
    let bytes = b"PK\x03\x04one";
    let sha256 = String::from(foundation_shared_kernel::Sha256Hex::of(bytes));
    let held = "alterd-jusurb-20990122-daily-20990122";
    seen.give(held, &sha256, NOW.parse()?);
    // Nine days before the 22nd, the first day its window may have begun.
    let mut body = file("20990122", "300001", bytes);
    body.extend(record("20990123", "", 0, "E1001", "300001"));
    rig.serve("300001", "20990113", body, 1).await;
    rig.serve("300001", "20990123", none("300001"), 1).await;
    let mut outs = [rig.out("building", seen)?];
    let failed = rig.walk(&mut outs).await?;
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(outs[0].1.landed(), 0);
    Ok(())
}

#[tokio::test]
async fn a_month_s_empty_days_are_asked_again_until_they_are_old() -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
    rig.first_day_of("area", "2098-11-10")?;
    for from in [
        "20981110", "20981120", "20981130", "20981210", "20981220", "20981230", "20990109",
        "20990119",
    ] {
        rig.serve("300006", from, none("300006"), 1).await;
    }
    let mut outs = [rig.out("area", Seen::default())?];
    assert!(rig.walk(&mut outs).await?.is_empty());
    // 62 days before the 25th is 2098-11-24.
    let note = outs[0].1.seen.get("asked-until-M-from-2098-11-10");
    assert_eq!(note, Some("2098-11-19"));
    Ok(())
}

#[tokio::test]
async fn an_earlier_first_day_asks_from_it_and_lands_no_file_twice() -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
    let bytes = b"PK\x03\x04one";
    let mut seen = Seen::default();
    let sha256 = String::from(foundation_shared_kernel::Sha256Hex::of(bytes));
    let at = NOW.parse()?;
    seen.give("alterd-jusurb-20990122-daily-20990122", &sha256, at);
    seen.give("asked-until-D-from-2099-01-21", "2099-01-25", at);
    rig.first_day_of("road_address_korean", "2099-01-11")?;
    let earlier = file("20990112", "100001", b"PK\x03\x04two");
    rig.serve("100001", "20990111", earlier, 1).await;
    let held = file("20990122", "100001", bytes);
    rig.serve("100001", "20990121", held, 1).await;
    let mut outs = [rig.out("road_address_korean", seen)?];
    let failed = rig.walk(&mut outs).await?;
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(outs[0].1.landed(), 1);
    Ok(())
}

#[tokio::test]
async fn a_failure_stops_its_code_before_the_days_after_it_and_a_refusal_stops_all(
) -> anyhow::Result<()> {
    let rig = Rig::new().await?;
    rig.serve("300001", "20990101", none("300001"), 1).await;
    let down = record("20990111", "", 0, "E1999", "300001");
    rig.serve("300001", "20990111", down, 1).await;
    rig.serve("300001", "20990121", none("300001"), 0).await;
    let refused = record("20990101", "", 0, "E0001", "300002");
    rig.serve("300002", "20990101", refused, 1).await;
    rig.serve("300003", "20990101", none("300003"), 0).await;
    let mut outs = [
        rig.out("building", Seen::default())?,
        rig.out("building_group", Seen::default())?,
        rig.out("road_section", Seen::default())?,
    ];
    let failed = rig.walk(&mut outs).await?;
    let codes: Vec<_> = failed.iter().map(|(code, _)| code.as_str()).collect();
    assert_eq!(codes, ["300001", "300002"]);
    let said = format!("{:#}", failed[0].1);
    assert!(said.contains("2099-01-11") && !said.contains("the-key"));
    assert_eq!(outs[0].1.seen.get("asked-until-D"), Some("2099-01-10"));
    Ok(())
}

#[tokio::test]
async fn a_file_keeps_the_key_it_always_had_and_its_record_what_was_said_of_it(
) -> anyhow::Result<()> {
    let rig = Rig::new().await?;
    rig.serve("300001", "20990101", none("300001"), 1).await;
    rig.serve("300001", "20990111", none("300001"), 1).await;
    let made = file("20990122", "300001", b"PK\x03\x04a");
    rig.serve("300001", "20990121", made, 1).await;
    let mut outs = [rig.out("building", Seen::default())?];
    assert!(rig.walk(&mut outs).await?.is_empty());
    let mut came = lines_of(&rig.storage, "jusogokr__building").await?;
    came.retain(|line| !line["object"].is_null());
    let [line] = came.as_slice() else {
        anyhow::bail!("{} files", came.len());
    };
    let id = "alterd-jusurb-20990122-daily-20990122";
    let key = format!("bronze/source=jusogokr__building/operation=juso_building/{id}.zip");
    assert_eq!(line["object"]["key"], key);
    assert_eq!(
        (&line["item"], &line["day"]),
        (&json!(id), &json!("2099-01-22"))
    );
    let said = &line["said"];
    assert_eq!(said["provider_file_id"], id);
    assert_eq!(said["provider_file_name"], "AlterD.JUSURB.20990122.ZIP");
    assert_eq!(said["operation"], "juso_building");
    assert_eq!(said["juso_header"]["base_date"], "20990122");
    Ok(())
}
