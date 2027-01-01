use std::sync::Mutex;

use async_trait::async_trait;
use collection_application::{
    SessionRecord, SessionTicket, SiteReply, SiteRequest, TransportError,
};
use foundation_outbox::{FileObjectStorage, ObjectStorageService as _};
use foundation_publisher_core::provider_outcome::{is_blocked, is_stop};
use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

use super::{due::Listed, *};
use crate::{
    media_store::MediaStore,
    recording_ledger::RecordingLedger,
    seen::{Seen, Told},
    sources::named,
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

    /// The datasets as the next run opens them: knowing what the landed details say.
    async fn next_outs(&self) -> anyhow::Result<Outs<'_>> {
        let mut outs = self.outs(&[]).await?;
        for slug in ["item_detail", "case_detail"] {
            let of = format!("source=courtauctiongokr__{slug}/");
            for object in self.ledger.objects()? {
                let key = object.object_key.as_str();
                if !key.contains(&of) {
                    continue;
                }
                let bytes = self.storage.read_object_bytes(key).await?;
                let out = outs.all.get_mut(slug).context("a dataset")?;
                let rule = rule(&self.spec.datasets[slug]).context("it is told")?;
                out.seen.count(&bytes, rule.told, night())?;
            }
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
    let most = budgets.details / crate::bronze_line_objects::close_after_seconds()? + 1;
    let contract: JsonValue = serde_json::from_str(CONTRACT)?;
    let taken = contract["silver_load"]["max_objects"].as_u64();
    assert!(Some(most) <= taken, "{most} objects of 물건상세 a night");
    Ok(())
}

#[tokio::test]
async fn a_run_lands_every_screen() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let site = Screens::new(ordinary);
    let mut outs = rig.outs(&[]).await?;
    let failed = collect(&rig.spec, &site, &mut outs, night(), night).await;
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(
        rig.landed()?,
        [
            "case-appraisal-part0001",
            "case-detail-part0001",
            "case-filing-part0001",
            "case-survey-part0001",
            "case-survey-report-part0001",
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
    let mut outs = rig.next_outs().await?;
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
    let gone = [
        ("case_detail", "B999999|20990130000001", "p open"),
        ("case_detail", "B999999|20990130000001|1", "D/1 20990101"),
    ];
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
        site.asked(CASE).is_empty(),
        "nothing left a list that is none"
    );
    Ok(())
}

#[tokio::test]
async fn a_page_that_keeps_failing_fails_the_run_and_the_next_asks_only_what_it_did_not_get(
) -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let site = Screens::new(|path: &str, body: &JsonValue| {
        let last = body["dma_pageInfo"]["pageNo"] == 2;
        (!(path == LIST && last)).then(|| ordinary(path, body))?
    });
    let gone = [
        ("case_detail", "B999999|20990130009999", "p open"),
        ("case_detail", "B999999|20990130009999|1", "D/1 20990101"),
    ];
    let mut outs = rig.outs(&gone).await?;
    let failed = collect(&rig.spec, &site, &mut outs, night(), night).await;
    let names: Vec<_> = failed.iter().map(|(what, _)| what.as_str()).collect();
    assert_eq!(names, ["item_search"]);
    assert!(is_stop(&failed[0].1), "no retry asks the whole list again");
    assert_eq!(
        site.asked(CASE).len(),
        50,
        "those listed, and not the one that is not"
    );

    // What came is not asked again: only the property of the page that did not come, and its case.
    let mut outs = rig.next_outs().await?;
    let whole = Screens::new(ordinary);
    let failed = collect(&rig.spec, &whole, &mut outs, night(), night).await;
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!((whole.asked(CASE).len(), whole.asked(DETAIL).len()), (1, 1));
    Ok(())
}

/// A screen the site answers no question of is no day without news: the run fails, and the rest lands.
#[tokio::test]
async fn a_screen_that_answers_none_of_its_questions_fails_the_run() -> anyhow::Result<()> {
    let empty = json!({"ipcheck": true, "dma_result": {}});
    for (screen, answer) in [(CASE, None), (DETAIL, None), (DETAIL, Some(empty))] {
        let rig = Rig::new()?;
        let site = Screens::new(move |path: &str, body: &JsonValue| {
            if path == screen {
                return answer.clone();
            }
            ordinary(path, body)
        });
        let mut outs = rig.outs(&[]).await?;
        let failed = collect(&rig.spec, &site, &mut outs, night(), night).await;
        let [(_, error)] = failed.as_slice() else {
            anyhow::bail!("{screen}: {failed:?}");
        };
        let why = "none of its 51 questions was answered";
        assert!(error.to_string().contains(why) && is_stop(error), "{error}");
        assert!(rig.landed()?.contains(&"item".to_owned()), "{screen}");

        // None of them is taken as read: the next day asks them all.
        let mut outs = rig.next_outs().await?;
        let again = Screens::new(ordinary);
        let next = night() + chrono::Duration::days(1);
        let failed = collect(&rig.spec, &again, &mut outs, next, night).await;
        assert!(failed.is_empty(), "{screen}: {failed:?}");
        assert_eq!(again.asked(screen).len(), 51, "{screen}");
    }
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

/// The cases that left the list and are asked, of what was last read as `seen` says, and the properties that wait for the
/// result of a sale.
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
    let of = |name: &str| name.replace("B999999|", "");
    Ok((
        left.cases.iter().map(|case| of(&case.key)).collect(),
        left.waiting.iter().map(|(name, _)| of(name)).collect(),
    ))
}

#[tokio::test]
async fn a_case_off_the_list_is_asked_until_the_results_of_its_sales_came_and_it_closed(
) -> anyhow::Result<()> {
    // Read on 2099-01-01 in Korea. A sale is named until its result came.
    let cases = [
        // One property still listed and one that left; sold, with the result to come; its sale to come; none to come.
        ("C1", "p open", vec![("1", "20990105"), ("10", "20990105")]),
        ("C2", "p open", vec![("1", "20990105")]),
        ("C3", "p open", vec![("1", "20990301")]),
        ("C4", "p open", vec![("1", "-")]),
        // Its result is in this run's list; in an earlier run's; an earlier sale's only.
        ("C5", "p open", vec![("1", "20990105")]),
        ("C6", "p open", vec![("1", "20990105")]),
        ("C7", "p open", vec![("1", "20990104")]),
        ("C8", "p closed", vec![("1", "20990105")]),
        // Sold before the last read, and too long ago for every day.
        ("C9", "p open", vec![("1", "20981201")]),
    ];
    let mut seen = vec![
        (
            "sale_result".to_owned(),
            "B999999|C6|1".to_owned(),
            "20990105".to_owned(),
        ),
        (
            "sale_result".to_owned(),
            "B999999|C7|1".to_owned(),
            "20981101".to_owned(),
        ),
    ];
    for (case, state, properties) in cases {
        let case = format!("B999999|{case}");
        for (order, sale) in properties {
            let property = format!("{case}|{order}");
            seen.push(("case_detail".to_owned(), property, format!("D/1 {sale}")));
        }
        seen.push(("case_detail".to_owned(), case, state.to_owned()));
    }
    let seen: Vec<_> = seen
        .iter()
        .map(|(slug, item, told)| (slug.as_str(), item.as_str(), told.as_str()))
        .collect();
    let on = |today| left(&seen, true, today);
    let named = |names: &[&str]| -> Vec<String> { names.iter().map(|&name| name.into()).collect() };
    // On the day of a sale it has no result yet.
    assert_eq!(on("2099-01-04").await?, (named(&[]), named(&[])));
    let waiting = named(&["C1|10", "C2|1", "C7|1"]);
    let asked = named(&["C1", "C2", "C7"]);
    assert_eq!(on("2099-01-06").await?, (asked.clone(), waiting.clone()));
    // A list not read whole says of nothing that it left.
    let unknown = left(&seen, false, "2099-01-06").await?;
    assert_eq!(unknown, (named(&[]), named(&[])));
    // Past the days of every day it is still asked once: none ran since the sale.
    assert_eq!(on("2099-01-25").await?, (asked, waiting));
    // Every open case off the list is asked every 30 days, whatever it waits for.
    let (asked, waiting) = on("2099-02-01").await?;
    assert_eq!(
        asked,
        named(&["C1", "C2", "C3", "C4", "C5", "C6", "C7", "C9"])
    );
    assert_eq!(waiting, named(&["C1|10", "C2|1", "C7|1", "C9|1"]));
    Ok(())
}

fn listed(case: &str, sale: &str) -> Listed {
    Listed {
        key: format!("B999999|{case}"),
        sale_date: sale.parse().ok(),
        status_code: "0002100001".to_owned(),
        print: "p".to_owned(),
        ..Listed::default()
    }
}

#[tokio::test]
async fn what_failed_is_due_the_next_day_and_what_is_new_goes_first() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    let site = rig.spec.site.as_ref().context("site")?;
    let cases = || {
        vec![
            listed("CHANGED", "2099-01-12"),
            listed("FAILED", "2099-01-20"),
            listed("LATE", "2099-02-01"),
            listed("SAME", "2099-01-20"),
            listed("SOON", "2099-01-11"),
        ]
    };
    let seen = [
        ("case_detail", "B999999|CHANGED", "q open"),
        ("case_detail", "B999999|FAILED", "p open failed"),
        ("case_detail", "B999999|SAME", "p open"),
    ];
    let outs = rig.outs(&seen).await?;
    let known = &outs.all["case_detail"].seen;
    let due = |today: &str| -> anyhow::Result<Vec<String>> {
        let due = due::cases(cases(), known, &site.recrawl, today.parse()?);
        let case = |one: Listed| one.key.split(PARTS).nth(1).map(str::to_owned);
        Ok(due.into_iter().filter_map(case).collect())
    };
    assert_eq!(due("2099-01-02")?, ["SOON", "LATE", "CHANGED", "FAILED"]);
    assert_eq!(due("2099-01-01")?, ["SOON", "LATE", "CHANGED"]);
    // Seven days before its sale the 매각물건명세서 opens.
    assert_eq!(
        due("2099-01-13")?,
        ["SOON", "LATE", "CHANGED", "FAILED", "SAME"]
    );
    Ok(())
}

/// Its photos come with every answer: a sale that nears, passes or moves asks a property's case again, not the property.
#[tokio::test]
async fn a_property_is_asked_again_only_for_new_papers_or_a_resale() -> anyhow::Result<()> {
    let rig = Rig::new()?;
    // Read on 2099-01-01 in Korea.
    let seen = [
        ("item_detail", "B999999|FAILED|1", "D/1 failed"),
        ("item_detail", "B999999|PRICE|1", "D/1"),
        ("item_detail", "B999999|RESALE|1", "D/1"),
        ("item_detail", "B999999|SAME|1", "D/1"),
        ("item_detail", "B999999|SPEC|1", "D/1"),
    ];
    let outs = rig.outs(&seen).await?;
    let details = &outs.all["item_detail"].seen;
    let property = |case: &str, sale: &str| listed(&format!("{case}|1"), sale);
    let properties = || {
        let mut all = vec![
            property("FAILED", "2099-01-20"),
            property("NEW", "2099-03-01"),
            property("PRICE", "2099-01-18"),
            property("RESALE", "2099-01-19"),
            property("SAME", "2099-01-03"),
            property("SPEC", "2099-01-17"),
        ];
        all[3].resale_ordered = "2099-01-01".parse().ok();
        all
    };
    let due = |cases: Option<&Seen>, today: &str| -> anyhow::Result<Vec<String>> {
        let due = due::details(properties(), details, cases, today.parse()?);
        let case = |one: Listed| one.key.split(PARTS).nth(1).map(str::to_owned);
        Ok(due.into_iter().filter_map(case).collect())
    };
    let mut cases = Seen::nothing("case_detail");
    for (name, papers) in [("PRICE", "D/2"), ("SAME", "D/1"), ("SPEC", "E/1")] {
        let property = format!("B999999|{name}|1");
        cases
            .note(&property, &format!("{papers} 20990120"), night())
            .await?;
    }
    let all = ["NEW", "SPEC", "PRICE", "RESALE", "FAILED"];
    assert_eq!(due(Some(&cases), "2099-01-02")?, all);
    assert_eq!(due(None, "2099-01-02")?, ["NEW", "RESALE", "FAILED"]);
    // Nothing asks again on the day of its read.
    assert_eq!(due(None, "2099-01-01")?, ["NEW"]);
    // A case that said it before the property was read says nothing new.
    let mut earlier = Seen::nothing("case_detail");
    let before = night() - chrono::Duration::days(2);
    earlier
        .note("B999999|SPEC|1", "E/1 20990120", before)
        .await?;
    assert_eq!(
        due(Some(&earlier), "2099-01-02")?,
        ["NEW", "RESALE", "FAILED"]
    );
    Ok(())
}

/// The cases are asked before the properties: what one just said of its papers is acted on that same night.
#[tokio::test]
async fn new_papers_a_case_names_are_read_the_same_night() -> anyhow::Result<()> {
    let answers = |path: &str, body: &JsonValue| match path {
        LIST => Some(page(&[row(1)], 1)),
        CASE => Some(
            json!({"ipcheck": true, "dma_csBasInf": {"ultmtDvsCd": "000"}, "dlt_dspslGdsDspslObjctLst": [
                {"dspslGdsSeq": 1, "dspslGdsSpcfcEcdocId": "E", "aeeEvlAmt": 1, "dspslDxdyYmd": "20990115"}]}),
        ),
        _ => ordinary(path, body),
    };
    let the_next_night = || night() + chrono::Duration::days(1);
    for (read, asked) in [("D/1", 1), ("E/1", 0)] {
        let rig = Rig::new()?;
        let site = Screens::new(answers);
        // The list says something new of the property, so its case is asked.
        let seen = [
            ("case_detail", "B999999|20990130000001", "before open"),
            ("item_detail", "B999999|20990130000001|1", read),
        ];
        let mut outs = rig.outs(&seen).await?;
        let failed = collect(
            &rig.spec,
            &site,
            &mut outs,
            the_next_night(),
            the_next_night,
        )
        .await;
        assert!(failed.is_empty(), "{failed:?}");
        let both = (site.asked(CASE).len(), site.asked(DETAIL).len());
        assert_eq!(both, (1, asked), "{read}");
    }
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
    let papers = json!({"dspslGdsSpcfcEcdocId": "D1", "aeeEvlAmt": 90});
    let read = detail("read", json!({ "dspslGdsDxdyInfo": papers }));
    assert_eq!(
        tell(told::details, vec![read.clone()])?,
        said(property, "D1/90")
    );
    let none = json!({ "dspslGdsDxdyInfo": {} });
    assert_eq!(
        tell(told::details, vec![detail("read", none)])?,
        said(property, "-/-")
    );
    // A failure keeps what the read before named, and an answer with nothing in it is one.
    for failed in [
        detail("failed", json!({})),
        detail("read", json!({})),
        detail("read", JsonValue::Null),
    ] {
        assert_eq!(
            tell(told::details, vec![read.clone(), failed.clone()])?,
            said(property, "D1/90 failed")
        );
        assert_eq!(
            tell(told::details, vec![failed])?,
            said(property, "- failed")
        );
    }
    assert!(tell(told::details, vec![json!({"request": {}})])?.is_empty());

    let (documents, case) = (&court.case_documents, "B999999|20990130099999");
    let request = documents.body(documents.case_detail()?, case, None);
    let answer = |outcome: &str, data: JsonValue| json!({"request": request, "list_fingerprint": "bb", "read_outcome": outcome, "body": body(data)});
    let lot = |order: u32, sale: &str| json!({"dspslGdsSeq": order, "dspslDxdyYmd": sale, "dspslGdsSpcfcEcdocId": "D1", "aeeEvlAmt": 90});
    let held = |order: u32, kind: &str, day: &str, result: &str| json!({"dspslGdsSeq": order, "auctnDxdyKndCd": kind, "dxdyYmd": day, "auctnDxdyRsltCd": result});
    // A row for each lot of a property. The first's next sale is to come; the second's was held; the third's was held and
    // its result is not said, though that of an earlier day is; the fourth has none.
    let open = json!({
        "dma_csBasInf": {"ultmtDvsCd": "000"},
        "dlt_dspslGdsDspslObjctLst": [
            lot(1, "20990215"), lot(1, "20990215"), lot(2, "20990115"), lot(3, "20990115"), lot(4, "")
        ],
        "dlt_rletCsGdsDtsDxdyInf": [
            held(1, "01", "20990115", "002"), held(2, "01", "20990115", "001"), held(2, "02", "20990122", ""),
            held(3, "01", "20981215", "002"), held(3, "01", "20990115", ""),
        ],
    });
    let told = tell(told::cases, vec![answer("read", open)])?;
    let of = |order: &str, sale: &str| (format!("{case}|{order}"), format!("D1/90 {sale}"));
    assert_eq!(
        told,
        [
            (case.to_owned(), "bb open".to_owned()),
            of("1", "20990215"),
            of("2", "-"),
            of("3", "20990115"),
            of("4", "-"),
        ]
    );
    let closed = json!({"dma_csBasInf": {"ultmtDvsCd": "001"}});
    let closed = answer("read", closed);
    assert_eq!(
        tell(told::cases, vec![closed.clone()])?,
        said(case, "bb closed")
    );
    let failed = answer("failed", json!({}));
    assert_eq!(
        tell(told::cases, vec![closed, failed.clone()])?,
        said(case, "bb closed failed")
    );
    assert_eq!(
        tell(told::cases, vec![failed])?,
        said(case, "bb open failed")
    );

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
        CASE => Some(
            json!({"ipcheck": true, "dma_csBasInf": {"ultmtDvsCd": "000"}, "dlt_dspslGdsDspslObjctLst": [{
                "cortOfcCd": "B999999", "csNo": body["dma_srchCsDtlInf"]["csNo"], "dspslGdsSeq": 1,
                "realGdsProgStat": "1", "bidDvsCd": "000331", "dspslDxdyYmd": "20990105",
                "orvParam": "opaque", "dspslGdsSpcfcEcdocId": "DOC1"}]}),
        ),
        _ => ordinary(path, body),
    });
    let mut outs = rig.outs(&[]).await?;
    let failed = collect(&rig.spec, &site, &mut outs, night(), night).await;
    let names: Vec<_> = failed.iter().map(|(what, _)| what.as_str()).collect();
    assert_eq!(names, ["sale_specifications"]);
    assert!(is_blocked(&failed[0].1));
    let asked = viewer.received_requests().await.unwrap_or_default().len();
    assert!((1..=4).contains(&asked), "{asked} of 51 versions");
    let landed = rig.landed()?;
    assert!(landed.contains(&"sale-specification-part0001".to_owned()));
    Ok(())
}
