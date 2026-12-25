use std::sync::Mutex;

use async_trait::async_trait;
use collection_application::{
    SessionRecord, SessionTicket, SiteReply, SiteRequest, TransportError,
};
use foundation_outbox::{FileObjectStorage, ObjectStorageService as _};
use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

use super::{due::Listed, *};
use crate::{
    media_store::MediaStore, recording_ledger::RecordingLedger, seen::Seen, sources::named,
};

// Synthetic only: made-up courts, cases and answers (public repository).

/// 02:00 on 2099-01-02 in Korea.
const NIGHT: &str = "2099-01-01T17:00:00Z";
const LIST: &str = "/pgj/pgjsearch/searchControllerMain.on";
const RESULTS: &str = "/pgj/pgjsearch/selectDspslSchdRsltSrch.on";
const DETAIL: &str = "/pgj/pgj15B/selectAuctnCsSrchRslt.on";
const CASE: &str = "/pgj/pgj15A/selectAuctnCsSrchRslt.on";
/// A JPEG start (the store reads the magic bytes) in base64.
const PHOTO: &str = "/9j/4AAQ";

fn night() -> DateTime<Utc> {
    NIGHT.parse().unwrap()
}

/// The site: its answer to each request, and every request it was sent.
struct Screens<A> {
    answer: A,
    asked: Mutex<Vec<(String, JsonValue)>>,
    renewed: Mutex<u64>,
}

impl<A> Screens<A>
where
    A: Fn(&str, &JsonValue) -> Option<JsonValue> + Send + Sync,
{
    /// `answer` gives the payload of a path and a body; none is an HTTP 500.
    fn new(answer: A) -> Self {
        Self {
            answer,
            asked: Mutex::default(),
            renewed: Mutex::default(),
        }
    }

    /// The bodies `path` was asked with.
    fn asked(&self, path: &str) -> Vec<JsonValue> {
        let asked = self.asked.lock().unwrap();
        let of_path = asked.iter().filter(|(asked, _)| asked == path);
        of_path.map(|(_, body)| body.clone()).collect()
    }
}

#[async_trait]
impl<A> CourtAuctionSessions for Screens<A>
where
    A: Fn(&str, &JsonValue) -> Option<JsonValue> + Send + Sync,
{
    async fn send(
        &self,
        request: &SiteRequest,
    ) -> Result<(SessionTicket, SiteReply), TransportError> {
        let body = request.body.clone().unwrap_or_default();
        let answer = (self.answer)(&request.path, &body);
        self.asked
            .lock()
            .unwrap()
            .push((request.path.clone(), body));
        let ticket = SessionTicket {
            slot: 0,
            generation: *self.renewed.lock().unwrap(),
        };
        let reply = answer.map_or_else(
            || SiteReply {
                status: 500,
                body: "oops".to_owned(),
            },
            |data| SiteReply {
                status: 200,
                body: json!({"status": 200, "data": data}).to_string(),
            },
        );
        Ok((ticket, reply))
    }

    async fn renew(&self, _: SessionTicket) {
        *self.renewed.lock().unwrap() += 1;
    }

    fn sessions(&self) -> Vec<SessionRecord> {
        Vec::new()
    }
}

/// One page of a list of `total` rows.
fn page(rows: &[JsonValue], total: usize) -> JsonValue {
    json!({"ipcheck": true, "dma_pageInfo": {"totalCnt": total.to_string()}, "dlt_srchResult": rows})
}

/// A listed property in progress whose sale is on 2099-01-15.
fn row(case: usize) -> JsonValue {
    json!({"boCd": "B999999", "saNo": format!("2099013000{case:04}"), "maemulSer": "1", "mokmulSer": "1",
           "mulJinYn": "Y", "maeGiil": "20990115", "jinstatCd": "0002100001"})
}

/// A site of 51 properties, two pages a condition, with one photo each and one round of every document.
fn ordinary(path: &str, body: &JsonValue) -> Option<JsonValue> {
    Some(match path {
        LIST => match body["dma_pageInfo"]["pageNo"].as_u64()? {
            1 => page(&(0..50).map(row).collect::<Vec<_>>(), 51),
            _ => page(&[row(50)], 51),
        },
        RESULTS => page(&[], 0),
        "/pgj/scframe/lib/sccd/list.on" => json!({"ipcheck": true, "sccdLst": [{"cd": "1"}]}),
        "/pgj/pgjComm/selectCortOfcCdLst.on" => {
            json!({"ipcheck": true, "result": [{"cortOfcCd": "B999999"}]})
        }
        DETAIL => json!({"ipcheck": true, "dma_result": {
            "csBaseInfo": {"ultmtDvsCd": "000"},
            "gdsDspslDxdyLst": [{"dxdyYmd": "20990115", "auctnDxdyRsltCd": ""}],
            "csPicLst": [{"picFile": PHOTO, "cortAuctnPicSeq": "1"}],
        }}),
        CASE => json!({"ipcheck": true, "dma_csBasInf": {"ultmtDvsCd": "000"}}),
        _ => json!({"ipcheck": true}),
    })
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
        let mut spec = named("courtauction-go-kr")?.0;
        let session = &mut spec.site.as_mut().context("site")?.session;
        session.block_waits_seconds = vec![0];
        session.failure_wait_seconds = 0;
        Ok(Self {
            spec,
            ledger: RecordingLedger::default(),
            storage: FileObjectStorage::new(root.path())?,
            _root: root,
        })
    }

    /// Every dataset of the source, knowing what `seen` says of it.
    async fn outs(&self, seen: &[(&str, &str, &str)]) -> anyhow::Result<Outs<'_>> {
        let mut outs = Outs::default();
        for (slug, dataset) in &self.spec.datasets {
            let mut known = Seen::nothing(slug);
            // The day before, in Korea.
            let before = night() - chrono::Duration::days(1);
            for (_, item, told) in seen.iter().filter(|(of, _, _)| of == slug) {
                known.note(item, told, before).await?;
            }
            let (ledger, storage) = (&self.ledger, &self.storage);
            let mut out = Bronze::new(&self.spec, dataset, known, ledger, storage, night());
            out.media = Some(MediaStore::of(storage));
            outs.all.insert(slug.clone(), out);
        }
        Ok(outs)
    }

    /// The names of the landed objects, without the bytes' hash.
    fn landed(&self) -> anyhow::Result<Vec<String>> {
        let mut names: Vec<_> = self
            .ledger
            .objects()?
            .iter()
            .filter_map(|object| {
                let key = object.object_key.as_str();
                let leaf = key.rsplit('/').next()?;
                Some(leaf.split("--sha256-").next()?.to_owned())
            })
            .collect();
        names.sort();
        Ok(names)
    }
}

#[test]
fn what_is_asked_and_how_it_is_answered_make_one_source() -> anyhow::Result<()> {
    let court = Court::compiled()?;
    let site = court.site()?;
    assert_eq!(site.budget_seconds.run, 16_000);
    // A field both texts state is a second copy.
    let mut spec = Spec::of(SOURCE)?;
    let detail = spec.datasets.get_mut("item_detail").context("a dataset")?;
    if let Mode::Screens(asked) = &mut detail.mode {
        asked.insert("result_pointer".to_owned(), json!("/data"));
    }
    let refused = Court::of(&spec).err().context("refused")?;
    assert!(refused.to_string().contains("item_detail.result_pointer"));
    Ok(())
}

/// The writer closes an object of 물건상세 every `close_after_seconds`: a night that made more than one Silver load takes
/// would leave the load a night further behind every night.
#[test]
fn a_night_s_detail_objects_fit_one_silver_load() -> anyhow::Result<()> {
    let budgets = Court::compiled()?.site()?.budget_seconds;
    let asking = budgets.run - budgets.specifications - budgets.cases;
    let most = asking / crate::bronze_line_objects::close_after_seconds()? + 1;
    let contract: JsonValue = serde_json::from_str(CONTRACT)?;
    let taken = contract["silver_load"]["max_objects"].as_u64();
    assert!(Some(most) <= taken, "{most} objects of 물건상세 a night");
    Ok(())
}

#[tokio::test]
async fn a_run_lands_every_screen_under_the_names_it_always_had() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let site = Screens::new(ordinary);
    let mut outs = rig.outs(&[]).await?;
    let failed = collect(&rig.spec, &site, &mut outs, night(), night).await;
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(
        rig.landed()?,
        [
            "case-appraisal",
            "case-detail",
            "case-filing",
            "case-survey",
            "case-survey-report",
            "common-code",
            "dividend-notice",
            "item",
            "item-detail-part0001",
            "sale-notice",
            "sale-result",
        ]
    );
    // Six conditions of two pages, each naming the same days a year around the run's own.
    let lists = site.asked(LIST);
    assert_eq!(lists.len(), 12);
    for asked in &lists {
        let days = &asked["dma_srchGdsDtlSrchInfo"];
        assert_eq!(
            (&days["bidBgngYmd"], &days["bidEndYmd"]),
            (&json!("20980102"), &json!("21000102"))
        );
    }
    assert_eq!(site.asked(DETAIL).len(), 51);
    assert_eq!(site.asked(CASE).len(), 51);

    // The next night owes none of it again, but the lists.
    let object = |slug: &str| {
        let objects = rig.ledger.objects().ok()?;
        let of = format!("source=courtauctiongokr__{slug}/");
        let object = objects.iter().find(|o| o.object_key.as_str().contains(&of));
        object.map(|object| object.object_key.as_str().to_owned())
    };
    let mut outs = rig.outs(&[]).await?;
    for slug in ["item_detail", "case_detail"] {
        let key = object(slug).context("it landed")?;
        let bytes = rig.storage.read_object_bytes(&key).await?;
        let out = outs.all.get_mut(slug).context("a dataset")?;
        let dataset = &rig.spec.datasets[slug];
        out.seen
            .count(&bytes, told(dataset).context("it is told")?, night())?;
    }
    let details = &outs.all["item_detail"].seen;
    let told = details.get("B999999|20990130000001|1").unwrap_or_default();
    assert!(told.ends_with(" 20990115"), "{told}");
    let again = Screens::new(ordinary);
    let failed = collect(&rig.spec, &again, &mut outs, night(), night).await;
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(
        (again.asked(LIST).len(), again.asked(DETAIL).len()),
        (12, 0)
    );
    assert_eq!(again.asked(CASE).len(), 0);
    Ok(())
}

#[tokio::test]
async fn a_block_renews_the_session_and_the_page_is_asked_again() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let blocks = Mutex::new(7);
    let site = Screens::new(move |path: &str, body: &JsonValue| {
        let mut left = blocks.lock().unwrap();
        if *left > 0 {
            *left -= 1;
            return Some(json!({"ipcheck": false}));
        }
        ordinary(path, body)
    });
    let mut outs = rig.outs(&[]).await?;
    let failed = collect(&rig.spec, &site, &mut outs, night(), night).await;
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(*site.renewed.lock().unwrap(), 7);
    assert_eq!(rig.landed()?.len(), 11);
    Ok(())
}

#[tokio::test]
async fn an_empty_country_is_no_list_and_the_rest_lands() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let site = Screens::new(|path: &str, body: &JsonValue| match path {
        LIST => Some(page(&[], 0)),
        _ => ordinary(path, body),
    });
    let gone = [("item_detail", "B999999|20990130000001|1", "p 20990101")];
    let mut outs = rig.outs(&gone).await?;
    let failed = collect(&rig.spec, &site, &mut outs, night(), night).await;
    let said: Vec<_> = failed.iter().map(|(_, error)| error.to_string()).collect();
    assert!(
        said.iter().any(|said| said.contains("no property")),
        "{said:?}"
    );
    let landed = rig.landed()?;
    assert!(!landed.contains(&"item".to_owned()) && landed.contains(&"sale-result".to_owned()));
    assert!(
        site.asked(DETAIL).is_empty(),
        "nothing left a list that is none"
    );
    Ok(())
}

#[tokio::test]
async fn a_page_that_keeps_failing_leaves_a_warning_and_no_property_is_taken_as_gone(
) -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let site = Screens::new(|path: &str, body: &JsonValue| {
        let last = body["dma_pageInfo"]["pageNo"] == 2;
        (!(path == LIST && last)).then(|| ordinary(path, body))?
    });
    let gone = [("item_detail", "B999999|20990130009999|1", "p 20990101")];
    let mut outs = rig.outs(&gone).await?;
    let failed = collect(&rig.spec, &site, &mut outs, night(), night).await;
    let names: Vec<_> = failed.iter().map(|(what, _)| what.as_str()).collect();
    assert_eq!(names, ["item_search"]);
    assert!(failed[0].1.is::<Stopped>(), "the next run asks it again");
    assert_eq!(
        site.asked(DETAIL).len(),
        50,
        "those listed, and not the one that is not"
    );
    Ok(())
}

#[tokio::test]
async fn a_site_that_answers_nothing_fails_the_run() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let site = Screens::new(|_: &str, _: &JsonValue| None);
    let mut outs = rig.outs(&[]).await?;
    let failed = collect(&rig.spec, &site, &mut outs, night(), night).await;
    let last = failed.last().context("a failure")?.1.to_string();
    assert!(last.contains("answered nothing"), "{last}");
    Ok(())
}

#[tokio::test]
async fn what_is_not_known_is_not_asked_and_the_lists_land() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let site = Screens::new(ordinary);
    let mut outs = rig.outs(&[]).await?;
    outs.unknown
        .extend(["item_detail", "case_detail"].map(str::to_owned));
    let failed = collect(&rig.spec, &site, &mut outs, night(), night).await;
    assert!(failed.is_empty(), "{failed:?}");
    assert!(site.asked(DETAIL).is_empty() && site.asked(CASE).is_empty());
    assert!(rig.landed()?.contains(&"item".to_owned()));
    Ok(())
}

/// The keys `left` asks, of what was last read as `details`, `cases` and `results` say.
async fn left(
    seen: &[(&str, &str, &str)],
    whole: bool,
    today: &str,
) -> anyhow::Result<(Vec<String>, Vec<String>)> {
    let rig = Rig::new()?;
    let court = Court::of(&rig.spec)?;
    let outs = rig.outs(seen).await?;
    let listed = [Listed {
        key: "B999999|C1|1".to_owned(),
        ..Listed::default()
    }];
    let results = [json!({
        "http_status": 200,
        "body": json!({"data": page(&[json!({"boCd": "B999999", "saNo": "C5", "maemulSer": "1", "maeGiil": "20990105"})], 1)})
            .to_string(),
    })
    .to_string()];
    let left = due::Left::of(
        &court,
        court.site()?,
        &outs,
        &listed,
        whole,
        &results,
        today.parse()?,
    )?;
    let keys = |left: Vec<Listed>| left.into_iter().map(|one| one.key).collect();
    Ok((keys(left.properties), keys(left.cases)))
}

#[tokio::test]
async fn a_property_off_the_list_is_asked_until_its_result_came_and_its_case_until_it_closed(
) -> anyhow::Result<()> {
    // Read on 2099-01-01 in Korea.
    let seen = [
        // Still listed; sold with a result to come; its sale to come; nothing to come; closed.
        ("item_detail", "B999999|C1|1", "p 20990105"),
        ("item_detail", "B999999|C2|1", "p 20990105"),
        ("item_detail", "B999999|C3|1", "p 20990301"),
        ("item_detail", "B999999|C4|1", "p open"),
        ("item_detail", "B999999|C4|2", "p closed"),
        // Its result is in this run's list; in an earlier run's; an earlier sale's only.
        ("item_detail", "B999999|C5|1", "p 20990105"),
        ("item_detail", "B999999|C6|1", "p 20990105"),
        ("item_detail", "B999999|C7|1", "p 20990104"),
        ("sale_result", "B999999|C6|1", "20990105"),
        ("sale_result", "B999999|C7|1", "20981101"),
        // Its case was closed since.
        ("item_detail", "B999999|C8|1", "p 20990105"),
        ("case_detail", "B999999|C8", "p closed"),
        ("case_detail", "B999999|C1", "p open"),
        ("case_detail", "B999999|C2", "p open"),
    ];
    let none: Vec<String> = Vec::new();
    let two = ["B999999|C2|1".to_owned(), "B999999|C7|1".to_owned()];
    // On the day of the sale it has none yet.
    assert_eq!(
        left(&seen, true, "2099-01-04").await?,
        (none.clone(), none.clone())
    );
    assert_eq!(
        left(&seen, true, "2099-01-06").await?,
        (two.to_vec(), none.clone())
    );
    // A list not read whole says of nothing that it left.
    assert_eq!(
        left(&seen, false, "2099-01-06").await?,
        (none.clone(), none.clone())
    );
    // Two weeks after the sale both are asked only every 30 days, and so is the open case that left the list.
    assert_eq!(left(&seen, true, "2099-01-25").await?, (none.clone(), none));
    let cases = vec!["B999999|C2".to_owned()];
    assert_eq!(
        left(&seen, true, "2099-02-01").await?,
        (two.to_vec(), cases)
    );
    Ok(())
}

#[tokio::test]
async fn what_failed_is_due_the_next_day_and_what_is_new_goes_first() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let site = rig.spec.site.as_ref().context("site")?;
    let one = |case: &str, sale: &str| Listed {
        key: format!("B999999|{case}|1"),
        sale_date: sale.parse().ok(),
        status_code: "0002100001".to_owned(),
        print: "p".to_owned(),
    };
    let listed = || {
        vec![
            one("CHANGED", "2099-01-12"),
            one("FAILED", "2099-01-20"),
            one("LATE", "2099-02-01"),
            one("SAME", "2099-01-20"),
            one("SOON", "2099-01-11"),
        ]
    };
    let seen = [
        ("item_detail", "B999999|CHANGED|1", "q open"),
        ("item_detail", "B999999|FAILED|1", "p open failed"),
        ("item_detail", "B999999|SAME|1", "p open"),
    ];
    let outs = rig.outs(&seen).await?;
    let known = &outs.all["item_detail"].seen;
    let due = |today: &str| -> anyhow::Result<Vec<String>> {
        let due = due::due(listed(), known, &site.recrawl, today.parse()?);
        let case = |one: Listed| one.key.split(PARTS).nth(1).map(str::to_owned);
        Ok(due.into_iter().filter_map(case).collect())
    };
    assert_eq!(due("2099-01-02")?, ["SOON", "LATE", "CHANGED", "FAILED"]);
    assert_eq!(due("2099-01-01")?, ["SOON", "LATE", "CHANGED"]);
    Ok(())
}

/// Each kind of line, as a run writes it, tells the key the run would ask with.
#[test]
fn the_landed_lines_tell_what_was_asked() -> anyhow::Result<()> {
    let court = Court::compiled()?;
    let known = Seen::nothing("a");
    let tell = |told: Told, lines: Vec<JsonValue>| -> anyhow::Result<Vec<(String, String)>> {
        let mut lines = lines.into_iter().map(Ok);
        Ok(told(&known, &mut lines)?.into_iter().collect())
    };
    let said = |key: &str, told: &str| vec![(key.to_owned(), told.to_owned())];
    let body = |data: JsonValue| json!({ "data": data }).to_string();

    let property = "B999999|20990130099999|1";
    let detail = |outcome: &str, result: JsonValue| {
        json!({"request": court.item_detail.body(property), "list_fingerprint": "aa",
               "read_outcome": outcome, "body": body(json!({"dma_result": result}))})
    };
    let sale = |day: &str, result: &str| json!({"dxdyYmd": day, "auctnDxdyRsltCd": result});
    let days = json!([
        sale("20990115", "002"),
        sale("20990215", ""),
        sale("20990315", "")
    ]);
    let open = json!({"csBaseInfo": {"ultmtDvsCd": "000"}, "gdsDspslDxdyLst": days});
    let closed = json!({"csBaseInfo": {"ultmtDvsCd": "001"}, "gdsDspslDxdyLst": days});
    let read = detail("read", open);
    assert_eq!(
        tell(told::details, vec![read.clone()])?,
        said(property, "aa 20990215")
    );
    assert_eq!(
        tell(told::details, vec![detail("read", closed)])?,
        said(property, "aa closed")
    );
    // A failure keeps how far it had come.
    let failed = detail("failed", json!({}));
    assert_eq!(
        tell(told::details, vec![read, failed])?,
        said(property, "aa 20990215 failed")
    );
    assert!(tell(told::details, vec![json!({"request": {}})])?.is_empty());

    let (documents, case) = (&court.case_documents, "B999999|20990130099999");
    let request = documents.body(documents.case_detail()?, case, None);
    let line = json!({"request": request, "list_fingerprint": "bb", "read_outcome": "read",
                      "body": body(json!({"dma_csBasInf": {"ultmtDvsCd": "001"}}))});
    assert_eq!(tell(told::cases, vec![line])?, said(case, "bb closed"));

    let results = |day: &str| {
        let row =
            json!({"boCd": "B999999", "saNo": "20990130099999", "maemulSer": "1", "maeGiil": day});
        json!({"body": body(page(&[row], 1))})
    };
    assert_eq!(
        tell(
            told::sale_results,
            vec![results("20990115"), results("20990108")]
        )?,
        said(property, "20990115")
    );

    let version = |outcome: &str| {
        json!({"request": {"court_office_code": "B999999", "case_no": "20990130099999", "item_seq": "1",
                           "document_id": "synthetic"}, "outcome": outcome})
    };
    let name = format!("{property}|synthetic");
    for done in ["stored", "gone"] {
        assert_eq!(
            tell(told::specifications, vec![version(done)])?,
            said(&name, done)
        );
    }
    for open in ["failed", "captcha", "not_stored", "no_document"] {
        let told = tell(told::specifications, vec![version(open)])?;
        assert!(told.is_empty(), "{open}");
    }

    let objects = |operation: &str, listed: JsonValue| {
        json!({"operation": operation, "body": body(json!({"dlt_dstrtDemnLstDts": listed})),
               "request": {"dma_srchDstrtDemnLstDts": {"cortOfcCd": "B999999", "csNo": "20990130099999"}}})
    };
    let operation = court.dividend_notices.objects_operation.as_str();
    let told = |line| tell(told::dividends, vec![line]);
    assert_eq!(told(objects(operation, json!([{}])))?, said(case, "1"));
    assert!(told(objects(operation, json!([])))?.is_empty());
    assert!(told(objects("another", json!([{}])))?.is_empty());
    Ok(())
}

/// The viewer has no session to renew: only the versions already in flight are asked.
#[tokio::test]
async fn a_viewer_that_refuses_ends_the_specifications_of_the_run() -> anyhow::Result<()> {
    let viewer = MockServer::start().await;
    Mock::given(path("/sgvo/sgvomain/selectDocVwrInf.on"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&viewer)
        .await;
    let mut rig = Rig::new()?;
    let specs = rig.spec.datasets.get_mut("sale_specification");
    if let Mode::Screens(asked) = &mut specs.context("a dataset")?.mode {
        asked.get_mut("viewer").context("the viewer")?["base_url"] = json!(viewer.uri());
    }
    let opened = json!({"ipcheck": true,
                        "dma_dspslSpcfcInfo": {"url": format!("{}/viewer", viewer.uri()), "encParam": "opaque"}});
    let site = Screens::new(move |path: &str, body: &JsonValue| match path {
        "/pgj/pgj15B/insertDspslGdsSpecArtcWdrwInf.on" => Some(opened.clone()),
        DETAIL => Some(json!({"ipcheck": true, "dma_result": {"dspslGdsDxdyInfo": {
            "cortOfcCd": "B999999", "csNo": body["dma_srchGdsDtlSrch"]["csNo"], "dspslGdsSeq": "1",
            "realMulKind": "1", "bidDvsCd": "000331", "dspslDxdyYmd": "20990105",
            "orvParam": "opaque", "dspslGdsSpcfcEcdocId": "DOC1"}}})),
        _ => ordinary(path, body),
    });
    let mut outs = rig.outs(&[]).await?;
    let failed = collect(&rig.spec, &site, &mut outs, night(), night).await;
    let names: Vec<_> = failed.iter().map(|(what, _)| what.as_str()).collect();
    assert_eq!(names, ["sale_specifications"]);
    assert!(failed[0].1.is::<Stopped>());
    let asked = viewer.received_requests().await.unwrap_or_default().len();
    assert!((1..=4).contains(&asked), "{asked} of 51 versions");
    assert!(rig.landed()?.contains(&"sale-specification".to_owned()));
    Ok(())
}
