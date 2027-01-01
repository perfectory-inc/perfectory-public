use std::sync::Arc;

use foundation_outbox::{FileObjectStorage, ObjectStorageService as _};
use foundation_publisher_core::provider_outcome::{is_blocked, is_stop};
use image::ImageFormat;
use serde_json::{json, Value};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, Request, ResponseTemplate,
};

use super::*;
use crate::{media_store::MediaStore, recording_ledger::RecordingLedger, run::collect, sources};

/// What the provider holds one day. Synthetic only: no real item number or address.
#[derive(Clone)]
struct Provider {
    items: Vec<Value>,
    announcements: Vec<Value>,
    /// The rounds whose result is out.
    results: Vec<&'static str>,
    /// The files that answer 503.
    broken: Vec<&'static str>,
    /// The kinds of the files each announcement names.
    attachments: Vec<&'static str>,
    /// The last bytes of every file.
    tail: &'static str,
    /// The items whose files answer 403, and those whose files answer a login page.
    refused: Vec<&'static str>,
    signed_out: Vec<&'static str>,
    /// The items whose own answers are empty.
    hidden: Vec<&'static str>,
    /// The code every question is refused with.
    refuses_with: Option<&'static str>,
}

impl Default for Provider {
    /// A round that stays open and an announcement without a file: neither list is ever empty.
    fn default() -> Self {
        Self {
            items: vec![round("Z-1", 1, "20990101000000", "209912311000")],
            announcements: vec![json!({"pbancMngNo": "Z-1"})],
            results: Vec::new(),
            broken: Vec::new(),
            attachments: Vec::new(),
            tail: "",
            refused: Vec::new(),
            signed_out: Vec::new(),
            hidden: Vec::new(),
            refuses_with: None,
        }
    }
}

fn round(item: &str, condition: i64, changed: &str, ends: &str) -> Value {
    json!({"cltrMngNo": item, "pbctCdtnNo": condition, "mdfcnDt": changed, "cltrBidEndDt": ends})
}

fn picture(side: u32, format: ImageFormat) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_luma8(side, side)
        .write_to(&mut out, format)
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
        let header = |code: &str| json!({"resultCode": code, "resultMsg": "synthetic"});
        let rows = match request.url.path().rsplit('/').next().unwrap_or_default() {
            "dnldFile.do" if self.broken.contains(&get("atchSn")) => {
                return ResponseTemplate::new(503)
            }
            "dnldFile.do" if self.refused.contains(&get("atchSn")) => {
                return ResponseTemplate::new(403)
            }
            "dnldFile.do" if self.signed_out.contains(&get("atchSn")) => {
                let login = "<html><form><input type=\"password\"></form></html>";
                return ResponseTemplate::new(200).set_body_string(login);
            }
            "dnldFile.do" => {
                const OLE: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
                let file = match get("downloadImageKind") {
                    "THNL_NM" => picture(100, ImageFormat::Png),
                    "PAPER" => picture(200, ImageFormat::Png),
                    "MAP" => picture(300, ImageFormat::Bmp),
                    "HWP" => [OLE, b"HWP Document File"].concat(),
                    "XLS" => OLE.to_vec(),
                    "GUARDED" => b"<DOCUMENT SAFER V2.0>synthetic".to_vec(),
                    "PAGE" => b"\n<html>synthetic</html>".to_vec(),
                    _ => picture(300, ImageFormat::Png),
                };
                let file = [&file, self.tail.as_bytes()].concat();
                return ResponseTemplate::new(200).set_body_bytes(file);
            }
            _ if get("serviceKey") != "the-key" || get("resultType") != "json" => {
                return ResponseTemplate::new(200).set_body_string("no key")
            }
            _ if self.refuses_with.is_some() => {
                let refusal = json!({"result": self.refuses_with.map(header)});
                return ResponseTemplate::new(200).set_body_json(refusal);
            }
            "getRlstDtlInf2" | "getCltrBidInf2" if self.hidden.contains(&get("cltrMngNo")) => {
                Vec::new()
            }
            "getRlstCltrList2" if get("prptDivCd") == "0007" && get("pvctTrgtYn") == "N" => {
                self.items.clone()
            }
            "getPbancList2" if get("prptDivCd") == "0007" => self.announcements.clone(),
            "getCltrBidRsltDtl2" => {
                let round = format!("{}/{}", get("cltrMngNo"), get("pbctCdtnNo"));
                let out = self.results.contains(&round.as_str());
                out.then(|| json!({"scfbAmt": 1})).into_iter().collect()
            }
            "getRlstDtlInf2" => vec![json!({
                "cltrMngNo": get("cltrMngNo"),
                "potoUrlList": [{"urlAdr": file(get("cltrMngNo"), "THNL_NM")}],
                "apslEvlClgList": [{"urlAdr": file(get("cltrMngNo"), "PAPER")}],
                "lmapUrlAdrList": match get("cltrMngNo") {
                    "E-1" => format!("{}|https://elsewhere.test/map.png", file("E-1", "MAP")),
                    item => file(item, "MAP"),
                },
            })],
            "getCltrBidInf2" => vec![json!({"cltrMngNo": get("cltrMngNo")})],
            "getPbancDtlInf2" => {
                let files = self.attachments.iter();
                let files: Vec<_> = files
                    .map(|kind| json!({"urlAdr": file("attachment", kind)}))
                    .collect();
                vec![json!({"pbancMngNo": get("pbancMngNo"), "atchFileList": files})]
            }
            _ => Vec::new(),
        };
        ResponseTemplate::new(200).set_body_json(if rows.is_empty() {
            json!({"result": header("03")})
        } else {
            json!({"header": header("00"), "body": {"items": {"item": rows}, "totalCount": rows.len()}})
        })
    }
}

struct Rig {
    spec: Spec,
    root: tempfile::TempDir,
    site: MockServer,
    seen: BTreeMap<String, Seen>,
}

impl Rig {
    async fn new() -> anyhow::Result<Self> {
        let (mut spec, _) = sources::named("data-go-kr-onbid")?;
        spec.media.as_mut().context("media")?.host = "127.0.0.1".to_owned();
        let seen = spec.datasets.keys();
        let seen = seen
            .map(|slug| (slug.clone(), Seen::nothing(slug)))
            .collect();
        Ok(Self {
            spec,
            root: tempfile::tempdir()?,
            site: MockServer::start().await,
            seen,
        })
    }

    /// One run as the engine makes it, and what it asked beside the lists: `<operation> <number>`.
    async fn run(&mut self, provider: &Provider, at: &str) -> anyhow::Result<Vec<String>> {
        let at = DateTime::parse_from_rfc3339(at)?.to_utc();
        self.site.reset().await;
        let provider = Arc::new(provider.clone());
        Mock::given(method("GET"))
            .respond_with(move |request: &Request| provider.answer(request))
            .mount(&self.site)
            .await;
        let http = Http::new(&self.spec, &self.site.uri())?;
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
            let seen = self.seen.insert(slug.to_owned(), Seen::nothing(slug));
            let seen = seen.context(slug)?;
            let mut out = Bronze::new(&self.spec, dataset, seen, &ledger, &storage, at);
            out.media = Some(MediaStore::of(&storage));
            let failed = collect(&[Box::new(api)], &http, &mut out).await.pop();
            self.seen.insert(slug.to_owned(), out.seen);
            for object in ledger.objects()? {
                let object = storage
                    .read_object_bytes(object.object_key.as_str())
                    .await?;
                let seen = self.seen.get_mut(slug).context(slug)?;
                let told = seen.count(&object, told(dataset.answers()?)?, at)?;
                if dataset.answers()?.page_rows.is_none() {
                    let operation = dataset.operation();
                    let names = told.keys().filter(|name| !name.starts_with("file "));
                    asked.extend(names.map(|name| format!("{operation} {name}")));
                }
            }
            if let Some((_, error)) = failed {
                return Err(error);
            }
        }
        Ok(asked)
    }
}

#[tokio::test]
async fn an_answer_is_asked_once_and_again_when_it_was_not_whole_or_the_provider_changed_it(
) -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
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

/// Thousands are on sale any day, so a list of none is the provider not answering us: no round has ended, and no result is
/// asked for.
#[tokio::test]
async fn a_list_of_nothing_fails_the_run_and_ends_no_round() -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
    let provider = Provider {
        items: vec![
            round("A-1", 1, "20990101000000", "209901101000"),
            round("B-1", 2, "20990101000000", "209901151000"),
        ],
        ..Provider::default()
    };
    rig.run(&provider, "2099-01-01T10:00:00Z").await?;
    let nothing = |items: bool| Provider {
        items: if items {
            provider.items.clone()
        } else {
            Vec::new()
        },
        announcements: Vec::new(),
        ..Provider::default()
    };
    for (day, items) in [(2, false), (3, true)] {
        let empty = rig
            .run(&nothing(items), &format!("2099-01-0{day}T10:00:00Z"))
            .await;
        let error = empty.err().context("a list is empty")?;
        assert!(is_stop(&error) && !is_blocked(&error), "{error:#}");
        let list = &rig.seen["onbid_real_estate_item"];
        for round in ["A-1/1", "B-1/2"] {
            assert!(list.get(round).is_some_and(|said| said != CLOSED));
        }
    }
    // The next whole one goes on where the last whole one was.
    assert_eq!(rig.run(&provider, "2099-01-04T10:00:00Z").await?, [""; 0]);
    Ok(())
}

/// A key the provider does not serve: it is asked once, and nothing lands.
#[tokio::test]
async fn a_refused_key_ends_the_run_at_its_first_question() -> anyhow::Result<()> {
    for code in ["20", "30", "31"] {
        let mut rig = Rig::new().await?;
        let provider = Provider {
            refuses_with: Some(code),
            ..Provider::default()
        };
        let refused = rig.run(&provider, "2099-01-01T10:00:00Z").await;
        let error = refused.err().context("the key is refused")?;
        assert!(is_blocked(&error), "{error:#}");
        let asked = rig.site.received_requests().await.unwrap_or_default();
        assert_eq!(asked.len(), 1, "{code}");
        assert!(rig.seen.values().all(|seen| seen.items().count() == 0));
    }
    Ok(())
}

/// The listed item and its bids are there, so an answer of none is no reading of them: three days, not for ever.
#[tokio::test]
async fn a_listed_item_answered_with_nothing_is_asked_again() -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
    let (shown, hidden) = (
        Provider {
            items: vec![round("A-1", 1, "20990101000000", "209901101000")],
            ..Provider::default()
        },
        vec!["A-1"],
    );
    let both = ["getRlstDtlInf2 A-1", "getCltrBidInf2 A-1"];
    for day in 1..=4 {
        let provider = Provider {
            hidden: hidden.clone(),
            ..shown.clone()
        };
        let asked = rig
            .run(&provider, &format!("2099-01-0{day}T10:00:00Z"))
            .await?;
        for ask in both {
            assert_eq!(asked.contains(&ask.to_owned()), day <= 3, "{ask} {day}");
        }
    }

    // One that answers the second day is whole.
    let mut rig = Rig::new().await?;
    let provider = Provider {
        hidden,
        ..shown.clone()
    };
    rig.run(&provider, "2099-01-01T10:00:00Z").await?;
    assert_eq!(rig.run(&shown, "2099-01-02T10:00:00Z").await?, both);
    assert_eq!(rig.run(&shown, "2099-01-03T10:00:00Z").await?, [""; 0]);
    Ok(())
}

/// One item's files refused are that item's own matter and it is asked again; when they go on, the provider refuses the
/// collector, and the items it was asked for since are asked again as if they had not been.
#[tokio::test]
async fn files_refused_one_item_after_another_end_the_run() -> anyhow::Result<()> {
    let names = ["A-1", "B-1", "C-1", "D-1", "E-2"];
    let items = || {
        let items = names.iter().zip(1..);
        items.map(|(name, condition)| round(name, condition, "20990101000000", "209901101000"))
    };
    let details = |names: &[&str]| -> Vec<String> {
        let details = names.iter().map(|name| format!("getRlstDtlInf2 {name}"));
        details.collect()
    };
    for by_login in [false, true] {
        let mut rig = Rig::new().await?;
        let of = |refused: &[&'static str]| {
            let (refused, signed_out) = if by_login {
                (Vec::new(), refused.to_vec())
            } else {
                (refused.to_vec(), Vec::new())
            };
            Provider {
                items: items().collect(),
                refused,
                signed_out,
                ..Provider::default()
            }
        };
        let refused = rig.run(&of(&names[1..]), "2099-01-01T10:00:00Z").await;
        let error = refused.err().context("the files are refused")?;
        assert!(is_blocked(&error), "{error:#}");
        let asked = rig.site.received_requests().await.unwrap_or_default();
        let asked = asked
            .iter()
            .filter(|request| request.url.path().ends_with("getRlstDtlInf2"));
        assert_eq!(asked.count(), 4, "the last is not asked for");

        // What came is kept, and one of the others alone does not end the run.
        let second = rig.run(&of(&["C-1"]), "2099-01-02T10:00:00Z").await?;
        assert_eq!(second[..4], details(&names[1..]));
        let third = rig.run(&of(&[]), "2099-01-03T10:00:00Z").await?;
        assert_eq!(third, details(&["C-1"]));
    }
    Ok(())
}

#[tokio::test]
async fn an_item_that_left_the_list_is_asked_until_its_files_came_or_three_times(
) -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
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
    let mut rig = Rig::new().await?;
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
    // A paper is kept where nothing is served from, whatever its format.
    let paper = item["apslEvlClgList"][0]["sha256"]
        .as_str()
        .context("appraisal")?;
    let at = |store: &str| format!("media/{store}/sha256/{paper}.png");
    assert!(storage.read_object_bytes(&at("received")).await.is_ok());
    assert!(storage.read_object_bytes(&at("display")).await.is_err());
    Ok(())
}

/// Bytes that changed under the same length tell the held file from one received again.
#[tokio::test]
async fn a_file_whose_address_announces_the_held_size_is_not_received_again() -> anyhow::Result<()>
{
    let mut rig = Rig::new().await?;
    let mut files = Vec::new();
    for (day, tail) in [(1, "a"), (2, "b"), (3, "bb")] {
        let provider = Provider {
            items: vec![round(
                "A-1",
                1,
                &format!("2099010{day}000000"),
                "209901101000",
            )],
            tail,
            ..Provider::default()
        };
        let asked = rig
            .run(&provider, &format!("2099-01-0{day}T10:00:00Z"))
            .await?;
        assert!(asked.contains(&"getRlstDtlInf2 A-1".to_owned()), "{day}");
        let seen = &rig.seen["onbid_real_estate_item_detail"];
        let held = seen.items().filter(|(name, ..)| name.starts_with("file "));
        files.push(
            held.map(|(_, facts, _)| facts.to_owned())
                .collect::<Vec<_>>(),
        );
    }
    // The photo, its original, the appraisal and the map: a bitmap, whose size tells only how wide and high it is.
    let received = |day: usize| {
        let pairs = files[day].iter().zip(&files[day - 1]);
        pairs.filter(|(new, old)| new != old).count()
    };
    assert_eq!([files[0].len(), received(1), received(2)], [4, 1, 4]);
    Ok(())
}

/// A page in a file's place is no file, so the notice is asked again, and what a document guard wrapped is one; a file of
/// whole sectors is received again though it is as long as before.
#[tokio::test]
async fn an_attachment_is_kept_as_received_whatever_its_kind() -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
    let storage = FileObjectStorage::new(rig.root.path())?;
    let mut days = Vec::new();
    for (day, tail, attachments) in [
        (1, "a", vec!["GUARDED", "HWP", "PAGE", "XLS"]),
        (2, "b", vec!["GUARDED", "HWP", "PAPER", "XLS"]),
        (3, "c", vec![]),
    ] {
        let provider = Provider {
            announcements: vec![json!({"pbancMngNo": "N-1"})],
            attachments,
            tail,
            ..Provider::default()
        };
        let asked = rig
            .run(&provider, &format!("2099-01-0{day}T10:00:00Z"))
            .await?;
        // The page left the first day's answer not whole.
        assert_eq!(
            asked.contains(&"getPbancDtlInf2 N-1".to_owned()),
            day < 3,
            "{day}"
        );
        let mut files = Vec::new();
        for (name, facts, _) in rig.seen["onbid_announcement_detail"].items() {
            if !name.starts_with("file ") {
                continue;
            }
            let file: Value = serde_json::from_str(facts)?;
            let text = |key: &str| file[key].as_str().map(str::to_owned).context("a fact");
            let (sha256, kind) = (text("sha256")?, text("media_format")?);
            let at = |store: &str| format!("media/{store}/sha256/{sha256}.{kind}");
            assert!(storage.read_object_bytes(&at("received")).await.is_ok());
            assert!(storage.read_object_bytes(&at("display")).await.is_err());
            files.push((kind, sha256));
        }
        days.push(files);
    }
    let kinds = |day: usize| -> Vec<&str> { days[day].iter().map(|(kind, _)| &**kind).collect() };
    assert_eq!(kinds(0), ["bin", "hwp", "bin"]);
    assert_eq!(kinds(1), ["bin", "hwp", "png", "bin"]);
    assert!(days[1].iter().all(|file| !days[0].contains(file)));
    Ok(())
}

/// None of whose files comes: three days, not for ever.
#[tokio::test]
async fn a_notice_whose_only_file_never_comes_is_asked_three_times() -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
    let provider = Provider {
        announcements: vec![json!({"pbancMngNo": "N-1"})],
        attachments: vec!["PAGE"],
        ..Provider::default()
    };
    for day in 1..=4 {
        let asked = rig
            .run(&provider, &format!("2099-01-0{day}T10:00:00Z"))
            .await?;
        let named = asked.contains(&"getPbancDtlInf2 N-1".to_owned());
        assert_eq!(named, day <= 3, "{day}");
    }
    Ok(())
}

/// Its lines do not say what was stored of each address, and it stored pictures and PDF alone.
#[test]
fn what_the_collector_before_the_engine_did_not_store_is_asked_for_however_often_it_asked(
) -> anyhow::Result<()> {
    let file = json!({"pbancMngNo": "N-1", "atchFileList": [{"urlAdr": "https://files.test/1"}]});
    let body = json!({"header": {"resultCode": "00"}, "body": {"items": {"item": [file]}, "totalCount": 1}});
    let before =
        json!({"request": {"pbancMngNo": "N-1"}, "http_status": 200, "body": body.to_string()});
    let mut since = before.clone();
    since["files"] = json!({});
    let mut listed = Seen::nothing("synthetic");
    let row = |_: &Seen, _: Lines<'_>| Ok(BTreeMap::from([("N-1".to_owned(), format!("{ROW}1"))]));
    let day = |day: i64| DateTime::<Utc>::UNIX_EPOCH + Duration::days(day);
    listed.count(&[], row, day(0))?;
    let told: Told = |seen, lines| told_details(seen, lines, "pbancMngNo");
    let mut seen = Seen::nothing("synthetic");
    for _ in 0..4 {
        seen.count(&gzip(vec![Ok(before.clone())])?, told, day(1))?;
        assert_eq!(announcements_owed(&listed, &seen).len(), 1);
    }
    for owed in [1, 1, 0] {
        seen.count(&gzip(vec![Ok(since.clone())])?, told, day(2))?;
        assert_eq!(announcements_owed(&listed, &seen).len(), owed);
    }
    Ok(())
}

#[tokio::test]
async fn a_file_that_moved_off_the_provider_s_host_is_not_followed() -> anyhow::Result<()> {
    let site = MockServer::start().await;
    let port = site.address().port();
    for (from, host) in [("/stays", "127.0.0.1"), ("/leaves", "localhost")] {
        let to = format!("http://{host}:{port}/file");
        Mock::given(path(from))
            .respond_with(ResponseTemplate::new(302).insert_header("location", to))
            .mount(&site)
            .await;
    }
    Mock::given(path("/file"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&site)
        .await;
    let mut rules = Rig::new().await?.spec.media.context("media")?;
    "127.0.0.1".clone_into(&mut rules.host);
    let client = crate::http::files_client("test", &rules)?;
    for (from, status) in [("stays", 200), ("leaves", 302)] {
        let answer = client.get(format!("{}/{from}", site.uri())).send().await?;
        assert_eq!(answer.status(), status);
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

/// `lines` as a landed object holds them.
fn gzip(lines: Vec<anyhow::Result<Value>>) -> anyhow::Result<Vec<u8>> {
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    for line in lines {
        std::io::Write::write_all(&mut gzip, format!("{}\n", line?).as_bytes())?;
    }
    Ok(gzip.finish()?)
}

#[test]
fn a_list_that_was_cut_short_ends_no_round() -> anyhow::Result<()> {
    let mut seen = Seen::nothing("synthetic");
    let two = [round("A-1", 1, "", ""), round("A-1", 2, "", "209901101000")];
    let told = told_rounds(&seen, &mut listed(&two, 2).into_iter())?;
    assert_eq!(told["A-1/1"], "open - -");
    assert_eq!(told["A-1/2"], "open - 20990110100000");
    let at = DateTime::<Utc>::UNIX_EPOCH;
    seen.count(&gzip(listed(&two, 2))?, told_rounds, at)?;
    // One of the two the provider counts, also when it then says there is none, or a combination never reached.
    assert!(seen
        .count(&gzip(listed(&two[..1], 2))?, told_rounds, at)?
        .is_empty());
    let mut broken = listed(&two[..1], 2);
    broken.push(Ok(json!({
        "request": {"prptDivCd": "0007", "pvctTrgtYn": "N"},
        "http_status": 200,
        "body": json!({"result": {"resultCode": "03"}}).to_string(),
    })));
    assert!(seen.count(&gzip(broken)?, told_rounds, at)?.is_empty());
    let mut short = listed(&two[..1], 1);
    short.pop();
    assert!(seen.count(&gzip(short)?, told_rounds, at)?.is_empty());
    // Whole: the other round has ended, and the one that is as it was says nothing.
    let told = seen.count(&gzip(listed(&two[..1], 1))?, told_rounds, at)?;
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
