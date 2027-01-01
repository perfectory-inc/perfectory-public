use chrono::{DateTime, Utc};
use collection_domain::BronzeObject;
use foundation_outbox::FileObjectStorage;
use foundation_publisher_core::provider_outcome::{is_blocked, is_stop};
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
        let first = Month::of("2006-01-01".parse()?).0;
        for month in first..Month::of("2026-12-01".parse()?).0 {
            let month = Month(month).name();
            let when = read
                .iter()
                .find(|(name, _)| *name == month)
                .map_or("2026-12-24T01:00:00Z", |(_, when)| when);
            let item = format!("real-transaction-land-trade-{month}");
            seen.note(&item, "sha", at(when)).await?;
            if let Some(regions) = asked_for {
                seen.note(&sigungu_of(&month), &regions.digest(), at(when))
                    .await?;
            }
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
async fn every_month_is_looked_at_when_its_regions_are_not_today_s_or_not_known(
) -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let (was, is) = (of(&["99001"]), of(&["99001", "99002"]));
    let every = 21 * 12;
    assert_eq!(rig.owed(&[], Some(&was), &is).await?.len(), every);
    assert_eq!(rig.owed(&[], None, &is).await?.len(), every);
    Ok(())
}

/// Every 시군구 answers one row that names it and the day it was asked.
async fn a_row_each(day: &str) -> MockServer {
    let server = MockServer::start().await;
    let day = day.to_owned();
    Mock::given(method("GET"))
        .respond_with(move |request: &wiremock::Request| {
            let asked: BTreeMap<_, _> = request.url.query_pairs().into_owned().collect();
            ResponseTemplate::new(200).set_body_json(json!({"response": {
                "header": {"resultCode": "000", "resultMsg": "OK"},
                "body": {"items": {"item": {"of": asked["LAWD_CD"], "day": day}}, "totalCount": 1}}}))
        })
        .mount(&server)
        .await;
    server
}

/// 2006-01, long past being asked again, under one list of 시군구 after another: what each run asked, and the 시군구 the
/// month's object holds after it, each with the run that asked it. A run learns what a month lacks from its object alone.
#[tokio::test]
async fn only_the_regions_a_month_lacks_are_asked_and_it_lands_whole() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let runs: [(&[&str], &[&str], &[&str]); 5] = [
        (
            &["98001", "99001"],
            &["98001", "99001"],
            &["98001 0", "99001 0"],
        ),
        // One more: it alone.
        (
            &["98001", "99001", "99002"],
            &["99002"],
            &["98001 0", "99001 0", "99002 1"],
        ),
        // The same list: nothing, and nothing lands.
        (
            &["98001", "99001", "99002"],
            &[],
            &["98001 0", "99001 0", "99002 1"],
        ),
        // One left for another of its 시도: that 시도, and no other.
        (
            &["98001", "99002", "99003"],
            &["99002", "99003"],
            &["98001 0", "99002 3", "99003 3"],
        ),
        // A 시도 became another.
        (
            &["97001", "99002", "99003"],
            &["97001"],
            &["97001 4", "99002 3", "99003 3"],
        ),
    ];
    let mut seen = Seen::nothing("datagokr__real_transaction_land_trade");
    let mut landed = Vec::new();
    for (run, (regions, asked, holds)) in runs.into_iter().enumerate() {
        let server = a_row_each(&run.to_string()).await;
        let http = Http::new(&rig.spec, &server.uri())?;
        let kind = rig.kind(&of(regions))?;
        let mut out = rig.bronze(seen);
        out.at += chrono::Duration::days(i64::try_from(run)?);
        kind.fetch(&Task("200601".to_owned()), &http, &mut out)
            .await?;
        let requests = server.received_requests().await.unwrap_or_default();
        let of_requests: Vec<_> = requests
            .iter()
            .filter_map(|request| {
                let mut pairs = request.url.query_pairs();
                pairs.find(|(name, _)| name == "LAWD_CD")
            })
            .map(|(_, code)| code.into_owned())
            .collect();
        assert_eq!(of_requests, asked, "{run}");
        let lines = out.month_lines("200601").await?.context("the month")?;
        let held: Vec<_> = lines
            .iter()
            .map(|line| -> anyhow::Result<String> {
                let line: serde_json::Value = serde_json::from_str(line)?;
                let body: serde_json::Value =
                    serde_json::from_str(line["body"].as_str().context("body")?)?;
                let row = &body["response"]["body"]["items"]["item"];
                Ok(format!(
                    "{} {}",
                    row["of"].as_str().context("of")?,
                    row["day"].as_str().context("day")?
                ))
            })
            .collect::<Result<_, _>>()?;
        assert_eq!(held, holds, "{run}");
        landed.push(out.landed());
        assert_eq!(
            out.seen.get(&sigungu_of("200601")),
            Some(of(regions).digest().as_str())
        );
        seen = out.seen;
    }
    assert_eq!(landed, [1, 1, 0, 1, 1]);
    Ok(())
}

/// A young month asked again: it lands when an answer changed, and otherwise only the day it was asked is kept.
#[tokio::test]
async fn a_month_that_answers_the_same_does_not_land_again() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let kind = rig.kind(&of(&["98001", "99001"]))?;
    let mut seen = Seen::nothing("datagokr__real_transaction_land_trade");
    let mut landed = Vec::new();
    // What the provider answers each day, and whether it is asked at all: twice on the second. On the last the month held
    // does not read back.
    for (days, says, is_asked) in [
        (0, "a", true),
        (1, "a", true),
        (1, "b", false),
        (2, "b", true),
        (3, "b", true),
    ] {
        if days == 3 {
            let item = "real-transaction-land-trade-202612";
            seen.note(item, "no object", at(NOW)).await?;
        }
        let server = a_row_each(says).await;
        let http = Http::new(&rig.spec, &server.uri())?;
        let mut out = rig.bronze(seen);
        out.at += chrono::Duration::days(days);
        assert_eq!(kind.owed(Month::named("202612")?, &out), is_asked, "{days}");
        if is_asked {
            kind.fetch(&Task("202612".to_owned()), &http, &mut out)
                .await?;
            assert_eq!(
                server.received_requests().await.unwrap_or_default().len(),
                2
            );
        }
        landed.push(out.landed());
        seen = out.seen;
    }
    assert_eq!(landed, [1, 0, 0, 1, 1]);
    Ok(())
}

/// The same answer to every question, and how often it was asked.
async fn always(code: &str) -> MockServer {
    let server = MockServer::start().await;
    let answer = json!({"response": {"header": {"resultCode": code, "resultMsg": "synthetic"}}});
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .mount(&server)
        .await;
    server
}

/// Nobody told a deal of a whole month in the whole country: that is the provider not answering us. Only the running month
/// starts so, and then nothing lands either.
#[tokio::test]
async fn a_month_empty_everywhere_fails_and_no_month_is_told_empty() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let kind = rig.kind(&of(&["98001", "99001"]))?;
    let nothing = always("03").await;
    let nothing = Http::new(&rig.spec, &nothing.uri())?;
    let mut out = rig.bronze(Seen::nothing("datagokr__real_transaction_land_trade"));
    let task = |month: &str| Task(month.to_owned());

    let fetched = kind.fetch(&task("202611"), &nothing, &mut out).await;
    let error = fetched.err().context("no month is empty")?;
    assert!(is_stop(&error) && !is_blocked(&error), "{error:#}");
    kind.fetch(&task("202612"), &nothing, &mut out).await?;
    assert_eq!((out.landed(), out.seen.items().count()), (0, 0));
    for month in ["202611", "202612"] {
        assert!(kind.owed(Month::named(month)?, &out), "{month}");
    }

    // A month that held deals yesterday is not empty today, the running one neither.
    let some = a_row_each("a").await;
    let some = Http::new(&rig.spec, &some.uri())?;
    kind.fetch(&task("202612"), &some, &mut out).await?;
    out.at += chrono::Duration::days(1);
    let fetched = kind.fetch(&task("202612"), &nothing, &mut out).await;
    assert!(fetched.is_err_and(|error| is_stop(&error)));
    assert_eq!(out.landed(), 1);
    assert!(kind.owed(Month::named("202612")?, &out));
    Ok(())
}

/// A refused key is asked once: no other 시군구, no other month.
#[tokio::test]
async fn a_refused_key_ends_the_kind_at_its_first_question() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let server = always("30").await;
    let http = Http::new(&rig.spec, &server.uri())?;
    let mut out = rig.bronze(Seen::nothing("datagokr__real_transaction_land_trade"));
    let kind = rig.kind(&of(&["99001", "99002"]))?;
    let failed = collect(&[Box::new(kind)], &http, &mut out).await;
    let [(_, error)] = failed.as_slice() else {
        anyhow::bail!("{failed:?}");
    };
    assert!(is_blocked(error), "{error:#}");
    let asked = server.received_requests().await.unwrap_or_default();
    assert_eq!(asked.len(), 1);
    assert_eq!((out.landed(), out.seen.items().count()), (0, 0));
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
    let digest = regions.digest();
    assert_eq!(out.seen.get(&sigungu_of("202612")), Some(digest.as_str()));
    assert_eq!(out.seen.get(&sigungu_of("202610")), None);
    Ok(())
}
