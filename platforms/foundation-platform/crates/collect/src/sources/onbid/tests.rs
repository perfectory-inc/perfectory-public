use std::sync::Arc;

use foundation_outbox::{FileObjectStorage, ObjectStorageService as _};
use serde_json::{json, Value};
use wiremock::{matchers::method, Mock, MockServer, Request, ResponseTemplate};

mod old;

use super::*;
use crate::{media_store::MediaStore, recording_ledger::RecordingLedger, run::collect, sources};

/// What the provider holds one day. Synthetic only: no real item number or address.
#[derive(Clone, Default)]
struct Provider {
    items: Vec<Value>,
    announcements: Vec<Value>,
    /// The rounds whose result is out.
    results: Vec<&'static str>,
    /// The files that answer 503.
    broken: Vec<&'static str>,
}

fn round(item: &str, condition: i64, changed: &str, ends: &str) -> Value {
    json!({"cltrMngNo": item, "pbctCdtnNo": condition, "mdfcnDt": changed, "cltrBidEndDt": ends})
}

fn png(side: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_luma8(side, side)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

impl Provider {
    fn answer(&self, request: &Request) -> ResponseTemplate {
        let asked: BTreeMap<_, _> = request.url.query_pairs().into_owned().collect();
        let get = |name: &str| asked.get(name).map_or("", String::as_str);
        // The request's own URL says localhost, whatever was asked.
        let site = request.headers.get("host");
        let base = site.and_then(|site| site.to_str().ok()).unwrap_or_default();
        let base = format!("http://{base}");
        let file = |name: &str, kind: &str| {
            format!("{base}/x/dnldFile.do?atchSn={name}&downloadImageKind={kind}")
        };
        let rows = match request.url.path().rsplit('/').next().unwrap_or_default() {
            "dnldFile.do" if self.broken.contains(&get("atchSn")) => {
                return ResponseTemplate::new(503)
            }
            "dnldFile.do" if get("downloadImageKind") == "PDF" => {
                let body = format!("%PDF-1.4 {}", get("atchSn"));
                return ResponseTemplate::new(200).set_body_bytes(body);
            }
            "dnldFile.do" => {
                let side = if get("downloadImageKind") == "THNL_NM" {
                    100
                } else {
                    300
                };
                return ResponseTemplate::new(200).set_body_bytes(png(side));
            }
            _ if get("serviceKey") != "the-key" || get("resultType") != "json" => {
                return ResponseTemplate::new(200).set_body_string("no key")
            }
            "getRlstCltrList2" if get("prptDivCd") == "0007" && get("pvctTrgtYn") == "N" => {
                self.items.clone()
            }
            "getPbancList2" | "getPbancBidRsltList2" if get("prptDivCd") == "0007" => {
                self.announcements.clone()
            }
            "getCltrBidRsltDtl2" => {
                let round = format!("{}/{}", get("cltrMngNo"), get("pbctCdtnNo"));
                let out = self.results.contains(&round.as_str());
                out.then(|| json!({"scfbAmt": 1})).into_iter().collect()
            }
            "getRlstDtlInf2" => vec![json!({
                "cltrMngNo": get("cltrMngNo"),
                "potoUrlList": [{"urlAdr": file(get("cltrMngNo"), "THNL_NM")}],
                "apslEvlClgList": [{"urlAdr": file(get("cltrMngNo"), "PDF"), "name": "appraisal"}],
                "lmapUrlAdrList": match get("cltrMngNo") {
                    "E-1" => format!("{}|https://elsewhere.test/map.png", file("map", "MAP")),
                    _ => file("map", "MAP"),
                },
            })],
            "getCltrBidInf2" => vec![json!({"cltrMngNo": get("cltrMngNo")})],
            "getPbancDtlInf2" => vec![json!({
                "pbancMngNo": get("pbancMngNo"),
                "atchFileList": [{"urlAdr": file(get("pbancMngNo"), "PDF")}],
            })],
            _ => Vec::new(),
        };
        let header = |code: &str| json!({"resultCode": code, "resultMsg": "synthetic"});
        ResponseTemplate::new(200).set_body_json(if rows.is_empty() {
            json!({"result": header("03")})
        } else {
            json!({"header": header("00"), "body": {"items": {"item": rows}, "totalCount": rows.len()}})
        })
    }
}

async fn serve(provider: &Provider) -> MockServer {
    let site = MockServer::start().await;
    let provider = Arc::new(provider.clone());
    Mock::given(method("GET"))
        .respond_with(move |request: &Request| provider.answer(request))
        .mount(&site)
        .await;
    site
}

struct Rig {
    spec: Spec,
    root: tempfile::TempDir,
    seen: BTreeMap<String, Seen>,
    /// Everything the last run left in the ledger and the store.
    landed: Vec<String>,
}

impl Rig {
    fn new() -> anyhow::Result<Self> {
        let (mut spec, _) = sources::named("data-go-kr-onbid")?;
        spec.media.as_mut().context("media")?.host = "127.0.0.1".to_owned();
        let seen = spec.datasets.keys();
        let seen = seen
            .map(|slug| (slug.clone(), Seen::nothing(slug)))
            .collect();
        Ok(Self {
            spec,
            root: tempfile::tempdir()?,
            seen,
            landed: Vec::new(),
        })
    }

    /// One run as the engine makes it, and what it asked beside the lists: `<operation> <number>`.
    async fn run(&mut self, provider: &Provider, at: &str) -> anyhow::Result<Vec<String>> {
        let site = serve(provider).await;
        self.run_at(&site, at).await
    }

    async fn run_at(&mut self, site: &MockServer, at: &str) -> anyhow::Result<Vec<String>> {
        let at = DateTime::parse_from_rfc3339(at)?.to_utc();
        self.landed.clear();
        let http = Http::new(&self.spec, &site.uri())?;
        let storage = FileObjectStorage::new(self.root.path())?;
        let mut asked = Vec::new();
        for slug in [
            "onbid_real_estate_item",
            "onbid_item_bid_result",
            "onbid_real_estate_item_detail",
            "onbid_item_bid_info",
            "onbid_announcement",
            "onbid_announcement_detail",
            "onbid_announcement_bid_result",
        ] {
            let (dataset, ledger) = (&self.spec.datasets[slug], RecordingLedger::default());
            let listed = dataset.answers()?.asked_of.as_ref();
            let listed = listed.map(|list| &self.seen[list]);
            let api = Api::of(&self.spec, dataset, &self.seen[slug], listed, at, "the-key")?;
            let nothing = Seen::nothing(slug);
            let mut out = Bronze::new(&self.spec, dataset, nothing, &ledger, &storage, at);
            out.media = Some(MediaStore::of(&storage));
            if let Some((_, error)) = collect(&[Box::new(api)], &http, &mut out).await.pop() {
                return Err(error);
            }
            let landed = crate::old_hub::landed(&ledger, self.root.path())?;
            self.landed.extend(landed);
            for object in ledger.objects()? {
                let object = storage
                    .read_object_bytes(object.object_key.as_str())
                    .await?;
                let seen = self.seen.get_mut(slug).context(slug)?;
                let told = seen.count(&object, told(dataset.answers()?)?, at)?;
                if dataset.answers()?.page_rows.is_none() {
                    let operation = dataset.operation();
                    asked.extend(told.keys().map(|name| format!("{operation} {name}")));
                }
            }
        }
        Ok(asked)
    }
}

#[tokio::test]
async fn an_answer_is_asked_once_and_again_when_it_was_not_whole_or_the_provider_changed_it(
) -> anyhow::Result<()> {
    let mut rig = Rig::new()?;
    let (whole, broken) = ("A-1", "B-1");
    let mut provider = Provider {
        items: vec![
            round(whole, 2, "20990101000000", "209901201000"),
            round(whole, 1, "20990101000000", "209901101000"),
            round(broken, 3, "20990101000000", "209901151000"),
        ],
        announcements: vec![json!({"pbancMngNo": "N-1", "of": 1})],
        broken: vec![broken],
        ..Provider::default()
    };
    // Each item through its rounds at once, each announcement once.
    let first = rig.run(&provider, "2098-12-31T15:10:00Z").await?;
    let each = [
        "getRlstDtlInf2 A-1",
        "getRlstDtlInf2 B-1",
        "getCltrBidInf2 A-1",
        "getCltrBidInf2 B-1",
    ];
    assert_eq!(first, [&each[..], &["getPbancDtlInf2 N-1"]].concat());

    // The round that left the list, and the detail whose photo did not come.
    provider.items.remove(1);
    let second = rig.run(&provider, "2099-01-01T15:10:00Z").await?;
    assert_eq!(second, ["getCltrBidRsltDtl2 A-1/1", "getRlstDtlInf2 B-1"]);

    // No result yet: another day. The provider changed the item and the announcement.
    provider.items[0] = round(whole, 2, "20990102120000", "209901201000");
    provider.announcements[0]["of"] = json!(2);
    provider.results = vec!["A-1/1"];
    provider.broken.clear();
    let third = rig.run(&provider, "2099-01-02T15:10:00Z").await?;
    assert_eq!(
        third,
        [
            &["getCltrBidRsltDtl2 A-1/1"],
            &each[..3],
            &["getPbancDtlInf2 N-1"]
        ]
        .concat()
    );

    // Everything is whole.
    assert_eq!(rig.run(&provider, "2099-01-03T15:10:00Z").await?, [""; 0]);
    Ok(())
}

#[tokio::test]
async fn an_item_that_left_the_list_is_asked_until_its_files_came_or_three_times(
) -> anyhow::Result<()> {
    let mut rig = Rig::new()?;
    let mut provider = Provider {
        items: vec![round("B-1", 3, "20990101000000", "209901021000")],
        broken: vec!["B-1"],
        results: vec!["B-1/3"],
        ..Provider::default()
    };
    rig.run(&provider, "2098-12-31T15:10:00Z").await?;
    provider.items = vec![round("C-1", 4, "20990101000000", "209901091000")];
    let second = rig.run(&provider, "2099-01-01T15:10:00Z").await?;
    assert!(second.contains(&"getCltrBidRsltDtl2 B-1/3".to_owned()));
    assert!(second.contains(&"getRlstDtlInf2 B-1".to_owned()));
    let third = rig.run(&provider, "2099-01-02T15:10:00Z").await?;
    assert_eq!(third, ["getRlstDtlInf2 B-1"]);
    assert_eq!(rig.run(&provider, "2099-01-03T15:10:00Z").await?, [""; 0]);
    Ok(())
}

#[tokio::test]
async fn the_answers_name_their_files_by_hash_and_never_the_key() -> anyhow::Result<()> {
    let mut rig = Rig::new()?;
    let provider = Provider {
        items: vec![round("E-1", 1, "20990101000000", "209901101000")],
        ..Provider::default()
    };
    rig.run(&provider, "2098-12-31T15:10:00Z").await?;
    let storage = FileObjectStorage::new(rig.root.path())?;
    let details = rig
        .root
        .path()
        .join("bronze/source=datagokr__onbid_real_estate_item_detail");
    let mut files = vec![details];
    let object = loop {
        let path = files.pop().context("no detail landed")?;
        if path.is_file() {
            break std::fs::read(path)?;
        }
        files.extend(std::fs::read_dir(path)?.flatten().map(|entry| entry.path()));
    };
    let mut text = String::new();
    std::io::Read::read_to_string(
        &mut flate2::read::MultiGzDecoder::new(object.as_slice()),
        &mut text,
    )?;
    assert!(!text.contains("the-key"));
    let line: Value = serde_json::from_str(&text)?;
    let answer: Value = serde_json::from_str(line["body"].as_str().context("body")?)?;
    let item = &answer["body"]["items"]["item"][0];
    let photo = item["potoUrlList"][0]["sha256"].as_str().context("photo")?;
    let original = &item["potoUrlListOriginal"][0];
    assert_eq!(item["potoUrlList"][0]["urlAdr"], format!("sha256:{photo}"));
    assert_ne!(original["sha256"], *photo);
    // Only the provider's own host was asked: the joined field keeps its text, and names one file.
    assert_eq!(
        item["lmapUrlAdrListMedia"].as_array().map(Vec::len),
        Some(1)
    );
    for file in [&item["potoUrlList"][0], original] {
        let key = format!(
            "media/display/sha256/{}.png",
            file["sha256"].as_str().context("sha256")?
        );
        let bytes = storage.read_object_bytes(&key).await?;
        assert_eq!(file["size_bytes"], bytes.len());
    }
    Ok(())
}

fn listed(rows: &[Value], total: usize) -> Vec<anyhow::Result<Value>> {
    let contract = Contract::compiled().unwrap();
    let answers = contract.combinations().into_iter().map(|(code, flag)| {
        let here = code == "0007" && flag == "N";
        let body = if here {
            json!({"header": {"resultCode": "00"}, "body": {"items": {"item": rows}, "totalCount": total}})
        } else {
            json!({"result": {"resultCode": "03"}})
        };
        Ok(json!({"request": {"prptDivCd": code, "pvctTrgtYn": flag}, "http_status": 200, "body": body.to_string()}))
    });
    answers.collect()
}

#[test]
fn a_list_that_was_cut_short_ends_no_round() -> anyhow::Result<()> {
    let mut seen = Seen::nothing("synthetic");
    let two = [round("A-1", 1, "", ""), round("A-1", 2, "", "209901101000")];
    let told = told_rounds(&seen, &mut listed(&two, 2).into_iter())?;
    assert_eq!(told["A-1/1"], "open - -");
    assert_eq!(told["A-1/2"], "open - 20990110100000");
    let object = |lines: Vec<anyhow::Result<Value>>| -> anyhow::Result<Vec<u8>> {
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        for line in lines {
            std::io::Write::write_all(&mut gzip, format!("{}\n", line?).as_bytes())?;
        }
        Ok(gzip.finish()?)
    };
    let at = DateTime::<Utc>::UNIX_EPOCH;
    seen.count(&object(listed(&two, 2))?, told_rounds, at)?;
    // One of the two the provider counts, or a combination never reached.
    assert!(seen
        .count(&object(listed(&two[..1], 2))?, told_rounds, at)?
        .is_empty());
    let mut short = listed(&two[..1], 1);
    short.pop();
    assert!(seen.count(&object(short)?, told_rounds, at)?.is_empty());
    // Whole: the other round has ended, and the one that is as it was says nothing.
    let told = seen.count(&object(listed(&two[..1], 1))?, told_rounds, at)?;
    assert_eq!(
        told,
        BTreeMap::from([("A-1/2".to_owned(), CLOSED.to_owned())])
    );
    Ok(())
}

#[test]
fn the_announcements_are_listed_from_the_day_they_were_last_read() -> anyhow::Result<()> {
    let (spec, _) = sources::named("data-go-kr-onbid")?;
    let answers = spec.datasets["onbid_announcement"].answers()?;
    let at = DateTime::parse_from_rfc3339("2099-06-20T15:10:00Z")?.to_utc();
    let from = |seen: &Seen| -> anyhow::Result<[String; 2]> {
        let asks = announcement_lists(&Contract::compiled()?, answers, seen, at)?;
        Ok([asks[0][2].1.clone(), asks[0][3].1.clone()])
    };
    let mut seen = Seen::nothing("synthetic");
    assert_eq!(from(&seen)?, ["20990618", "20990820"]);
    let read = |_: &Seen, _: Lines<'_>| {
        Ok(BTreeMap::from([(
            "announcement-list".to_owned(),
            "read".to_owned(),
        )]))
    };
    seen.count(&[], read, at - Duration::days(1))?;
    assert_eq!(from(&seen)?, ["20990618", "20990820"]);
    seen.count(&[], read, at - Duration::days(10))?;
    assert_eq!(from(&seen)?, ["20990611", "20990820"]);
    Ok(())
}

/// The catalog row's two words of the dataset are the source's own now: its Korean name, and how often it is asked.
fn but_for_the_catalog_s_words(rows: Vec<String>) -> anyhow::Result<Vec<String>> {
    let rows = rows.into_iter().map(|text| {
        let Ok(mut row) = serde_json::from_str::<Value>(&text) else {
            return Ok(text);
        };
        if let Some(row) = row
            .as_object_mut()
            .filter(|row| row.contains_key("auth_kind"))
        {
            row.remove("name").context("name")?;
            row.remove("collection_frequency")
                .context("collection_frequency")?;
        }
        Ok(row.to_string())
    });
    let mut rows = rows.collect::<anyhow::Result<Vec<_>>>()?;
    rows.sort();
    Ok(rows)
}

/// The stored files of a run's root, by their path under it.
fn media(root: &std::path::Path) -> anyhow::Result<BTreeMap<String, Vec<u8>>> {
    let (mut left, mut files) = (vec![root.join("media")], BTreeMap::new());
    while let Some(path) = left.pop() {
        if path.is_dir() {
            left.extend(std::fs::read_dir(path)?.flatten().map(|entry| entry.path()));
        } else {
            let name = path.strip_prefix(root)?.to_string_lossy().into_owned();
            files.insert(name, std::fs::read(path)?);
        }
    }
    Ok(files)
}

#[tokio::test]
async fn the_engine_lands_what_the_old_onbid_collector_landed() -> anyhow::Result<()> {
    let mut rig = Rig::new()?;
    let (mut state, old_root) = (old::State::default(), tempfile::tempdir()?);
    let storage = FileObjectStorage::new(old_root.path())?;
    // What the provider holds each day, what is asked beside the lists, and how many objects land.
    let mut provider = Provider {
        items: vec![
            round("A-1", 2, "20990101000000", "209901201000"),
            round("A-1", 1, "20990101000000", "209901101000"),
            round("B-1", 3, "20990101000000", "209901151000"),
            round("E-1", 5, "20990101000000", "209901021000"),
        ],
        announcements: vec![
            json!({"pbancMngNo": "N-1", "of": 1}),
            json!({"pbancMngNo": "N-2", "of": 1}),
        ],
        broken: vec!["B-1", "E-1"],
        ..Provider::default()
    };
    let mut days = vec![("2098-12-31T15:10:00Z", provider.clone(), 8, 6)];
    // A round ended, and an item whose photo had not come.
    provider.items.remove(3);
    provider.items.remove(1);
    provider.results = vec!["E-1/5"];
    days.push(("2099-01-01T15:10:00Z", provider.clone(), 4, 5));
    // The provider changed an item and an announcement, and gives the photos.
    provider.items[0] = round("A-1", 2, "20990103000500", "209901201000");
    provider.announcements[0]["of"] = json!(2);
    provider.results.push("A-1/1");
    provider.broken.clear();
    days.push(("2099-01-02T15:10:00Z", provider.clone(), 6, 7));
    // Nothing is owed: the three lists alone.
    days.push(("2099-01-03T15:10:00Z", provider, 0, 3));
    for (at, provider, asked, objects) in days {
        let site = serve(&provider).await;
        assert_eq!(rig.run_at(&site, at).await?.len(), asked, "{at}");
        let ledger = RecordingLedger::default();
        let now = DateTime::parse_from_rfc3339(at)?.to_utc();
        old::run_old(&mut state, &site.uri(), now, &ledger, &storage).await?;
        assert_eq!(ledger.objects()?.len(), objects, "{at}");
        let old = crate::old_hub::landed(&ledger, old_root.path())?;
        let new = std::mem::take(&mut rig.landed);
        assert_eq!(
            but_for_the_catalog_s_words(old)?,
            but_for_the_catalog_s_words(new)?,
            "{at}"
        );
    }
    let stored = media(old_root.path())?;
    assert!(stored.len() > 3);
    assert_eq!(stored, media(rig.root.path())?);
    Ok(())
}
