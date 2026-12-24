use collection_domain::BronzeObject;
use foundation_outbox::FileObjectStorage;
use foundation_publisher_core::provider_outcome::is_stop;
use serde_json::json;
use wiremock::{
    matchers::{method, query_param},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::{recording_ledger::RecordingLedger, run::collect, seen::Seen, sources};

const SLUG: &str = "real_transaction_land_trade";
/// 01:10 on 2026-12-25 in Korea.
const NOW: &str = "2026-12-24T16:10:00Z";

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).unwrap().to_utc()
}

fn of(sigungu: &[&str]) -> Regions {
    Regions {
        sigungu: sigungu.iter().map(|&code| code.to_owned()).collect(),
    }
}

struct Rig {
    spec: Spec,
    ledger: RecordingLedger,
    storage: FileObjectStorage,
    _root: tempfile::TempDir,
}

impl Rig {
    fn new() -> anyhow::Result<Self> {
        let root = tempfile::tempdir()?;
        Ok(Self {
            spec: sources::named("real-transaction-open-api")?.0,
            ledger: RecordingLedger::default(),
            storage: FileObjectStorage::new(root.path())?,
            _root: root,
        })
    }

    fn bronze(&self, seen: Seen) -> Bronze<'_> {
        let dataset = &self.spec.datasets[SLUG];
        Bronze::new(
            &self.spec,
            dataset,
            seen,
            &self.ledger,
            &self.storage,
            at(NOW),
        )
    }

    fn kind(&self, regions: &Regions) -> anyhow::Result<Kind> {
        Kind::of(&self.spec, &self.spec.datasets[SLUG], regions, "the-key")
    }

    /// The months owed when every month but the last was read at its instant in `read`, or long ago, for `asked_for`.
    async fn owed(
        &self,
        read: &[(&str, &str)],
        asked_for: Option<&Regions>,
        now_for: &Regions,
    ) -> anyhow::Result<Vec<String>> {
        let mut seen = Seen::nothing("datagokr__real_transaction_land_trade");
        if let Some(regions) = asked_for {
            seen.note(SIGUNGU, &regions.digest(), at("2006-01-01T00:00:00Z"))
                .await?;
        }
        let first = Month::of("2006-01-01".parse()?).0;
        for month in first..Month::of("2026-12-01".parse()?).0 {
            let month = Month(month).name();
            let when = read
                .iter()
                .find(|(name, _)| *name == month)
                .map_or("2026-12-24T01:00:00Z", |(_, when)| when);
            let item = format!("real-transaction-land-trade-{month}");
            seen.note(&item, "sha", at(when)).await?;
        }
        let http = Http::new(&self.spec, "http://127.0.0.1:9")?;
        let tasks = self.kind(now_for)?.plan(&self.bronze(seen), &http).await?;
        Ok(tasks.into_iter().map(|task| task.0).collect())
    }
}

#[test]
fn every_dataset_has_a_first_month_and_the_rules_grow_in_age() -> anyhow::Result<()> {
    let (spec, _) = sources::named("real-transaction-open-api")?;
    let first: FirstMonths = serde_json::from_str(DATASETS)?;
    assert!(spec.datasets.keys().eq(first.datasets.keys()));
    for dataset in spec.datasets.values() {
        assert!(dataset.operation().starts_with("getRTMSDataSvc"));
        Kind::of(&spec, dataset, &of(&["99001"]), "the-key")?;
    }
    let rules = spec.months.context("months")?;
    assert!((1..=1000).contains(&rules.page_rows));
    assert!(rules
        .asked_again
        .windows(2)
        .all(|pair| pair[0].up_to_months < pair[1].up_to_months));
    Ok(())
}

#[tokio::test]
async fn a_month_is_owed_until_it_is_read_and_again_while_it_is_young() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let regions = of(&["99001", "99002"]);
    let read = [
        // Two months old, read yesterday in Korea though less than a day ago; and today.
        ("202611", "2026-12-23T16:20:00Z"),
        ("202610", "2026-12-24T15:10:00Z"),
        // Under a year: read six days ago, and a week.
        ("202608", "2026-12-18T16:20:00Z"),
        ("202607", "2026-12-17T16:20:00Z"),
        // Under two years: read 29 days ago, and 30.
        ("202506", "2026-11-25T16:20:00Z"),
        ("202505", "2026-11-24T16:20:00Z"),
        // Older: read once.
        ("201005", "2020-01-01T00:00:00Z"),
    ];
    let owed = rig.owed(&read, Some(&regions), &regions).await?;
    assert_eq!(owed, ["202612", "202611", "202607", "202505"]);
    Ok(())
}

#[tokio::test]
async fn every_month_is_owed_when_its_regions_are_not_today_s_or_not_known() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let (was, is) = (of(&["99001"]), of(&["99001", "99002"]));
    let every = 21 * 12;
    assert_eq!(rig.owed(&[], Some(&was), &is).await?.len(), every);
    assert_eq!(rig.owed(&[], None, &is).await?.len(), every);
    // A month this list was asked for already waits its turn: one of last year read since is not among them.
    let mut seen = Seen::nothing("datagokr__real_transaction_land_trade");
    seen.note(SIGUNGU, &is.digest(), at("2026-12-20T00:00:00Z"))
        .await?;
    for (month, when) in [
        ("201005", "2026-12-20T00:00:00Z"),
        ("201004", "2026-12-19T00:00:00Z"),
    ] {
        let item = format!("real-transaction-land-trade-{month}");
        seen.note(&item, "sha", at(when)).await?;
    }
    let http = Http::new(&rig.spec, "http://127.0.0.1:9")?;
    let tasks = rig.kind(&is)?.plan(&rig.bronze(seen), &http).await?;
    assert!(!tasks.contains(&Task("201005".to_owned())));
    assert!(tasks.contains(&Task("201004".to_owned())));
    Ok(())
}

/// One answer a 시군구 and page; the quota is spent when 2026-10 is asked.
async fn provider() -> MockServer {
    let server = MockServer::start().await;
    let rows = |count: usize, total: u64| {
        ResponseTemplate::new(200).set_body_json(json!({"response": {
            "header": {"resultCode": "000", "resultMsg": "OK"},
            "body": {"items": {"item": vec![json!({"dealAmount": "1"}); count]}, "totalCount": total}}}))
    };
    let asked = |sigungu: &str, page: &str| {
        Mock::given(method("GET"))
            .and(query_param("LAWD_CD", sigungu))
            .and(query_param("pageNo", page))
    };
    asked("99001", "1")
        .respond_with(rows(2, 3))
        .mount(&server)
        .await;
    asked("99001", "2")
        .respond_with(rows(1, 3))
        .mount(&server)
        .await;
    asked("99002", "1")
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"response": {"header": {"resultCode": "03"}}})),
        )
        .mount(&server)
        .await;
    Mock::given(query_param("DEAL_YMD", "202610"))
        .respond_with(ResponseTemplate::new(429).set_body_string("API token quota exceeded"))
        .with_priority(1)
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn a_month_lands_whole_and_a_spent_quota_ends_the_kind() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let server = provider().await;
    let http = Http::new(&rig.spec, &server.uri())?;
    let regions = of(&["99001", "99002"]);
    let mut out = rig.bronze(Seen::nothing("datagokr__real_transaction_land_trade"));
    let failed = collect(&[Box::new(rig.kind(&regions)?)], &http, &mut out).await;
    // December and November landed; October met the quota, and nothing older was asked.
    let names: Vec<&str> = failed.iter().map(|(what, _)| what.as_str()).collect();
    assert_eq!(names, ["202610"]);
    assert!(is_stop(&failed[0].1));
    assert_eq!(
        server.received_requests().await.unwrap_or_default().len(),
        7
    );
    let objects: Vec<BronzeObject> = rig.ledger.objects()?;
    assert_eq!(objects.len(), 2);
    let december = &objects[0];
    assert_eq!(
        december.object_key.as_str(),
        format!(
            "bronze/source=datagokr__real_transaction_land_trade/\
             real-transaction-land-trade-202612--sha256-{}.gz",
            december.checksum_sha256
        )
    );
    assert_eq!(december.request_params["deal_ymd"], "202612");
    assert_eq!(out.received_at("202612"), Some(at(NOW)));
    assert_eq!(out.seen.get(SIGUNGU), Some(regions.digest().as_str()));
    Ok(())
}
