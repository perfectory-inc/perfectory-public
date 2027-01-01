use std::io::Read as _;

use flate2::read::MultiGzDecoder;
use foundation_outbox::{FileObjectStorage, ObjectStorageService as _};
use foundation_publisher_core::provider_outcome::is_blocked;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::{received::lines_of, sources, spec::Spec};

// Synthetic only: made-up post ids, titles and file ids (public repository).

/// One dataset of posts over the days: what Bronze holds of it, and what that tells.
struct Rig {
    site: MockServer,
    spec: Spec,
    source: &'static str,
    slug: &'static str,
    root: tempfile::TempDir,
    seen: Seen,
    listed: Seen,
    keys: Vec<String>,
}

impl Rig {
    async fn new(source: &'static str, slug: &'static str) -> anyhow::Result<Self> {
        let site = MockServer::start().await;
        let (mut spec, _) = sources::named(source)?;
        spec.base_url = site.uri();
        spec.media.as_mut().context("media")?.host = "127.0.0.1".to_owned();
        Ok(Self {
            site,
            spec,
            source,
            slug,
            root: tempfile::tempdir()?,
            seen: Seen::default(),
            listed: Seen::default(),
            keys: Vec::new(),
        })
    }

    async fn serve(&self, at: &str, answer: ResponseTemplate) {
        let mock = Mock::given(method("GET")).and(path(at));
        mock.respond_with(answer).mount(&self.site).await;
    }

    /// One run of the source's own board, and the lines it landed.
    async fn run(&mut self, at: &str) -> anyhow::Result<(anyhow::Result<()>, Vec<JsonValue>)> {
        let at = DateTime::parse_from_rfc3339(at)?.to_utc();
        let board = sources::named(self.source)?
            .1
            .board(&self.spec.datasets[self.slug], at)?;
        self.walk(board.as_ref(), at).await
    }

    /// How many posts the next walk would read.
    async fn count(&mut self, board: &dyn Board, at: DateTime<Utc>) -> anyhow::Result<usize> {
        let dataset = &self.spec.datasets[self.slug];
        let http = Http::new(&self.spec, &self.spec.base_url)?;
        let storage = FileObjectStorage::new(self.root.path())?;
        let seen = std::mem::take(&mut self.seen);
        let out = Bronze::new(&self.spec, dataset, seen, &storage, at)?;
        let owed = count(board, dataset.posts()?, &http, &out).await;
        assert_eq!(out.landed(), 0, "a count lands nothing");
        self.seen = out.seen;
        owed
    }

    async fn walk(
        &mut self,
        board: &dyn Board,
        at: DateTime<Utc>,
    ) -> anyhow::Result<(anyhow::Result<()>, Vec<JsonValue>)> {
        let dataset = &self.spec.datasets[self.slug];
        let posts = dataset.posts()?;
        let http = Http::new(&self.spec, &self.spec.base_url)?;
        let storage = FileObjectStorage::new(self.root.path())?;
        let source = self.spec.bronze_source(dataset)?;
        let before = lines_of(&storage, &source).await?.len();
        let seen = std::mem::take(&mut self.seen);
        let mut out = Bronze::new(&self.spec, dataset, seen, &storage, at)?;
        out.media = Some(MediaStore::of(&storage));
        let listed = std::mem::take(&mut self.listed);
        let list = posts.kept_in.as_ref().unwrap_or(&dataset.slug);
        let list = &self.spec.datasets[list];
        let mut kept = Bronze::new(&self.spec, list, listed, &storage, at)?;
        let lists = posts.kept_in.is_some().then_some(&mut kept);
        let walked = walk(board, posts, &http, &mut out, lists).await;
        (self.seen, self.listed) = (out.seen, kept.seen);

        let mut lines = Vec::new();
        for came in &lines_of(&storage, &source).await?[before..] {
            let key = came["object"]["key"].as_str().context("a file")?;
            let object = storage.read_object_bytes(key).await?;
            self.seen.count(&object, told, at)?;
            let mut text = String::new();
            MultiGzDecoder::new(object.as_slice()).read_to_string(&mut text)?;
            for line in text.lines() {
                lines.push(serde_json::from_str(line)?);
            }
            self.keys.push(key.to_owned());
        }
        if posts.kept_in.is_some() {
            let lists = lines_of(&storage, &self.spec.bronze_source(list)?).await?;
            let keys = lists
                .iter()
                .filter_map(|came| came["object"]["key"].as_str());
            self.keys.extend(keys.map(str::to_owned));
        }
        Ok((walked, lines))
    }
}

fn day(day: u32) -> anyhow::Result<DateTime<Utc>> {
    Ok(DateTime::parse_from_rfc3339(&format!("2099-01-{day:02}T03:00:00Z"))?.to_utc())
}

/// What a site answers to one that is not signed in.
const LOGIN: &str = "\r\n<!DOCTYPE html><html><body><input type=\"password\"></body></html>";

/// A provider in memory: its pages, and the ids of the posts that do not come.
#[derive(Default)]
struct Memory {
    pages: Vec<Vec<&'static str>>,
    total: Option<u64>,
    broken: Vec<&'static str>,
    walked: std::sync::Mutex<Vec<u32>>,
}

#[async_trait]
impl Board for Memory {
    async fn page(&self, number: u32, _: &Http) -> anyhow::Result<Page> {
        self.walked
            .lock()
            .map_err(|_| anyhow::anyhow!("lock"))?
            .push(number);
        let page = self.pages.get(number as usize - 1).context("no page")?;
        let rows = page.iter().map(|id| Listed {
            id: (*id).to_owned(),
            row: json!({"title": id}),
        });
        Ok(Page {
            rows: rows.collect(),
            total: self.total,
            last: number as usize == self.pages.len(),
            served: None,
        })
    }

    async fn post(&self, listed: &Listed, _: &Http) -> anyhow::Result<Post> {
        ensure!(!self.broken.contains(&listed.id.as_str()), "cut");
        Ok(Post::Found {
            body: JsonValue::Null,
            files: Vec::new(),
        })
    }

    fn line(&self, read: Read<'_>) -> JsonValue {
        envelope("memory", read)
    }
}

fn ids(lines: &[JsonValue]) -> Vec<&str> {
    lines
        .iter()
        .filter_map(|line| line["notice_id"].as_str())
        .collect()
}

#[test]
fn a_print_hashes_the_named_fields_in_order_and_nothing_else() {
    let fields = ["title".to_owned(), "sk_cnt".to_owned()];
    let row = json!({"title": "가상 공고", "sk_cnt": 2, "rn": 1});
    let renumbered = json!({"title": "가상 공고", "sk_cnt": 2, "rn": 9});
    let changed = json!({"title": "가상 공고", "sk_cnt": 3, "rn": 1});
    assert_eq!(print(&row, &fields), print(&renumbered, &fields));
    assert_ne!(print(&row, &fields), print(&changed, &fields));
    let turned = ["sk_cnt".to_owned(), "title".to_owned()];
    assert_ne!(print(&row, &fields), print(&row, &turned));
    assert_eq!(print(&row, &[]), "", "a post that never changes");
}

#[tokio::test]
async fn a_list_is_read_to_the_first_page_that_owes_nothing_once_every_post_is_known(
) -> anyhow::Result<()> {
    let mut rig = Rig::new("factoryon", "industrial_land_sale_notice_detail").await?;
    let mut board = Memory {
        pages: vec![vec!["5", "4"], vec!["3", "2"], vec!["1"]],
        total: Some(5),
        broken: vec!["2"],
        ..Memory::default()
    };
    assert_eq!(rig.count(&board, day(1)?).await?, 5);
    let (walked, lines) = rig.walk(&board, day(1)?).await?;
    walked?;
    assert_eq!(rig.count(&board, day(1)?).await?, 0, "all were read");
    assert_eq!(
        ids(&lines),
        ["5", "4", "3", "2", "1"],
        "a failed read is a line too"
    );
    assert_eq!(lines[3]["read_outcome"], "failed");
    assert_eq!(lines[3]["error"], "cut");

    // The same day a failed post is not asked again; the next day it is only when its page is read.
    let (_, lines) = rig.walk(&board, day(1)?).await?;
    assert!(lines.is_empty());
    board.broken.clear();
    board.pages.insert(0, vec!["7", "6"]);
    board.total = Some(7);
    assert_eq!(rig.count(&board, day(2)?).await?, 2);
    board.walked = std::sync::Mutex::default();
    let (walked, lines) = rig.walk(&board, day(2)?).await?;
    walked?;
    assert_eq!(ids(&lines), ["7", "6"]);
    let pages = std::mem::take(&mut board.walked).into_inner();
    assert_eq!(pages.unwrap_or_default(), [1, 2], "the second owes nothing");
    board.pages.remove(0);
    let (_, lines) = rig.walk(&board, day(3)?).await?;
    assert_eq!(ids(&lines), [""; 0]);
    board.pages.remove(0);
    let (_, lines) = rig.walk(&board, day(3)?).await?;
    assert_eq!(ids(&lines), ["2"]);
    Ok(())
}

#[tokio::test]
async fn a_site_that_does_not_answer_ends_the_run_and_what_was_read_lands() -> anyhow::Result<()> {
    let mut rig = Rig::new("kicox", "industrial_land_sale_notice_detail").await?;
    let mut board = Memory {
        pages: vec![vec!["8", "7", "6", "5", "4", "3", "2"]],
        broken: vec!["7", "6", "5", "4", "3"],
        ..Memory::default()
    };
    let (walked, lines) = rig.walk(&board, day(1)?).await?;
    let error = walked.err().context("five in a row")?;
    assert!(format!("{error:#}").starts_with("5 posts in a row were not read"));
    assert_eq!(ids(&lines), ["8", "7", "6", "5", "4", "3"]);
    assert_eq!(rig.keys.len(), 1);
    assert!(rig.keys[0].contains("industrial-land-sale-notice-detail-000--sha256-"));

    // Fewer than five, but none was read.
    board.pages = vec![vec!["7", "6"]];
    let (walked, lines) = rig.walk(&board, day(2)?).await?;
    assert!(walked.is_err());
    assert_eq!(lines.len(), 2);
    Ok(())
}

#[tokio::test]
async fn every_file_is_stored_once_and_its_line_says_what_became_of_it() -> anyhow::Result<()> {
    let mut rig = Rig::new("ilis", "industrial_complex_notice_detail").await?;
    let list = json!({"result": {"dataList": [{"ref_seq": 99_001}, {"ref_seq": "99002"}, {}]}});
    Mock::given(method("POST"))
        .and(path("/il/danref/list.do"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&list))
        .mount(&rig.site)
        .await;
    let file = |name: &str, used: &str| json!({"real_file_name": name, "file_path": "/up/1", "use_yn": used});
    let named = [
        file("f-pdf", "Y"),
        file("f-hwp", "Y"),
        file("f-old", "N"),
        file("f-gone", "Y"),
        file("f-again", "Y"),
    ];
    let post = json!({"code": 200, "result": {"ref_seq": 99_001, "saveFiles": named}});
    let answer = ResponseTemplate::new(200).set_body_json(&post);
    rig.serve("/il/danref/det.do/99001", answer).await;
    let post = json!({"result": {"saveFiles": [file("f-busy", "Y")]}});
    let answer = ResponseTemplate::new(200).set_body_json(&post);
    rig.serve("/il/danref/det.do/99002", answer).await;
    let pdf = b"%PDF-1.7 synthetic".to_vec();
    let mut hwp = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    hwp.extend_from_slice(b"....HWP Document File");
    for (name, answer) in [
        (
            "f-pdf",
            ResponseTemplate::new(200).set_body_bytes(pdf.clone()),
        ),
        ("f-again", ResponseTemplate::new(200).set_body_bytes(pdf)),
        ("f-hwp", ResponseTemplate::new(200).set_body_bytes(hwp)),
        ("f-gone", ResponseTemplate::new(404)),
        ("f-busy", ResponseTemplate::new(503)),
    ] {
        Mock::given(method("GET"))
            .and(path("/cmm/file/download"))
            .and(query_param("real_file_name", name))
            .respond_with(answer)
            .mount(&rig.site)
            .await;
    }

    let (walked, lines) = rig.run("2099-01-01T03:00:00Z").await?;
    walked?;
    let [busy, whole] = lines.as_slice() else {
        bail!("{} lines", lines.len());
    };
    assert_eq!(busy["notice_sequence"], 99_002, "the newest first");
    assert_eq!(busy["read_outcome"], "incomplete");
    let became = &busy["body"]["result"]["saveFiles"][0]["store_outcome"];
    assert_eq!(became, "failed");
    assert_eq!(whole["read_outcome"], "read", "gone and withdrawn settle");
    let files = whole["body"]["result"]["saveFiles"].as_array();
    let files = files.context("the files")?;
    let became: Vec<_> = files.iter().map(|file| &file["store_outcome"]).collect();
    assert_eq!(
        became,
        ["stored", "stored", "withdrawn", "gone", "deduplicated"]
    );
    assert_eq!(files[1]["media_format"], "hwp");
    assert_eq!(files[3]["http_status"], 404);
    assert_eq!(files[0]["file_sequence"], 1);
    let url = format!(
        "{}/cmm/file/download?real_file_name=f-pdf&file_path=%2Fup%2F1",
        rig.spec.base_url
    );
    assert_eq!(files[0]["source_url"], json!(url));
    let sha256 = files[0]["sha256"].as_str().context("a hash")?;
    let storage = FileObjectStorage::new(rig.root.path())?;
    let stored = format!("media/received/sha256/{sha256}.pdf");
    assert!(storage.read_object_sha256(&stored).await?.is_some());

    // The one whose file did not come is asked the next day, alone.
    let (_, lines) = rig.run("2099-01-02T03:00:00Z").await?;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["notice_sequence"], 99_002);
    Ok(())
}

#[tokio::test]
async fn a_page_in_place_of_a_file_is_not_kept_and_its_post_is_asked_again() -> anyhow::Result<()> {
    let mut rig = Rig::new("ilis", "industrial_complex_notice_detail").await?;
    let list = json!({"result": {"dataList": [{"ref_seq": 99_001}]}});
    Mock::given(method("POST"))
        .and(path("/il/danref/list.do"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&list))
        .mount(&rig.site)
        .await;
    let file = |name: &str| json!({"real_file_name": name, "file_path": "/up/1", "use_yn": "Y"});
    let post = json!({"result": {"saveFiles": [file("f-error"), file("f-table")]}});
    let answer = ResponseTemplate::new(200).set_body_json(&post);
    rig.serve("/il/danref/det.do/99001", answer).await;
    let error = "\r\n<!DOCTYPE html><html><body>잠시 뒤 다시 이용해 주세요</body></html>";
    let error = ResponseTemplate::new(200).set_body_string(error);
    // A table of a spreadsheet program is a page by its bytes and a file by what the provider says of it.
    let table = ResponseTemplate::new(200)
        .insert_header("content-disposition", "attachment; filename=\"a.xls\"")
        .set_body_string("<html><table><tr><td>99</td></tr></table></html>");
    let whole = ResponseTemplate::new(200).set_body_bytes(b"%PDF-1.7 synthetic".to_vec());
    for (name, answer, times) in [
        ("f-error", error, 1),
        ("f-error", whole, 1),
        ("f-table", table, 2),
    ] {
        Mock::given(method("GET"))
            .and(path("/cmm/file/download"))
            .and(query_param("real_file_name", name))
            .respond_with(answer)
            .up_to_n_times(times)
            .mount(&rig.site)
            .await;
    }

    let mut days = Vec::new();
    for at in ["2099-01-01T03:00:00Z", "2099-01-02T03:00:00Z"] {
        let (walked, lines) = rig.run(at).await?;
        walked?;
        let files = lines[0]["body"]["result"]["saveFiles"].clone();
        let became = [0, 1].map(|place: usize| files[place]["store_outcome"].clone());
        days.push((lines[0]["read_outcome"].clone(), became));
        let sha256 = files[0]["sha256"].as_str().context("a hash")?;
        let format = files[0]["media_format"].as_str().context("a format")?;
        let storage = FileObjectStorage::new(rig.root.path())?;
        let stored = format!("media/received/sha256/{sha256}.{format}");
        let stored = storage.read_object_sha256(&stored).await?;
        assert_eq!(stored.is_some(), at.starts_with("2099-01-02"));
    }
    assert_eq!(
        days,
        [
            (json!("incomplete"), [json!("no_file"), json!("stored")]),
            (json!("read"), [json!("stored"), json!("deduplicated")]),
        ]
    );
    let (_, lines) = rig.run("2099-01-03T03:00:00Z").await?;
    assert!(lines.is_empty(), "a post read whole is settled");
    Ok(())
}

#[tokio::test]
async fn a_kept_list_lands_when_it_changed_and_a_post_is_asked_again_when_its_row_did(
) -> anyhow::Result<()> {
    let mut rig = Rig::new("ilis", "industrial_land_sale_notice_detail").await?;
    let found = json!({"code": 200, "result": {"par_seq": 99_901}});
    let gone = json!({"code": 400, "msg": "synthetic", "result": null});
    for (id, body) in [("99901", found), ("99902", gone)] {
        let answer = ResponseTemplate::new(200).set_body_json(&body);
        rig.serve(&format!("/il/parcel/det.do/{id}"), answer).await;
    }
    let mut asked = Vec::new();
    for (at, title) in [(1, "가상"), (2, "가상"), (3, "가상 정정")] {
        let list = json!({"code": 200, "result": {"cnt": 2, "dataList": [
            {"par_seq": 99_901, "title": title, "rn": 1},
            {"par_seq": 99_902, "title": "내려간 가상 공고", "rn": 2},
        ]}});
        let mock = Mock::given(method("POST")).and(path("/il/parcel/list.do"));
        let _served = mock
            .respond_with(ResponseTemplate::new(200).set_body_json(&list))
            .mount_as_scoped(&rig.site)
            .await;
        let (walked, lines) = rig.run(&day(at)?.to_rfc3339()).await?;
        walked?;
        asked.push(ids(&lines).join(" "));
        if at == 1 {
            assert_eq!(lines[0]["read_outcome"], "gone");
            assert_eq!(lines[0]["http_status"], 400);
            assert_eq!(lines[1]["notice_source"], "ilis");
            assert_eq!(lines[1]["list_row"]["rn"], 1);
        }
    }
    assert_eq!(asked, ["99902 99901", "", "99901"]);
    let lists = rig.keys.iter();
    let lists: BTreeSet<_> = lists
        .filter(|key| key.contains("industrial-land-sale-notice-list-0001--sha256-"))
        .collect();
    assert_eq!(lists.len(), 2, "an unchanged list is the same object");
    assert!(lists.iter().all(|key| {
        key.starts_with("bronze/source=industrylandorkr__industrial_land_sale_notice_list/")
    }));
    Ok(())
}

#[tokio::test]
async fn a_site_that_refuses_the_collector_is_asked_nothing_more() -> anyhow::Result<()> {
    let list = include_str!("../../sources/factoryon/list.html");
    let post = include_str!("../../sources/factoryon/post.html");
    for answer in [
        ResponseTemplate::new(403),
        ResponseTemplate::new(404),
        ResponseTemplate::new(200).set_body_string("<html>접근이 제한되었습니다</html>"),
    ] {
        let mut rig = Rig::new("factoryon", "industrial_land_sale_notice_detail").await?;
        let listed = ResponseTemplate::new(200).set_body_string(list);
        rig.serve("/bbs/lttotNdDspsPblancList.do", listed).await;
        Mock::given(method("GET"))
            .and(query_param("selectBbsSn", "99902"))
            .respond_with(ResponseTemplate::new(200).set_body_string(post))
            .mount(&rig.site)
            .await;
        let file = ResponseTemplate::new(200).set_body_bytes(b"%PDF-1.7 synthetic".to_vec());
        rig.serve("/bbs/atchFileDownload.do", file).await;
        Mock::given(method("GET"))
            .and(query_param("selectBbsSn", "99901"))
            .respond_with(answer)
            .expect(1)
            .mount(&rig.site)
            .await;
        let (walked, lines) = rig.run("2099-01-01T03:00:00Z").await?;
        let error = walked.err().context("the site refused")?;
        assert!(is_stop(&error), "{error:#}");
        assert_eq!(ids(&lines), ["99902"], "what was read before landed");
        let files = lines[0]["attachments"].as_array().context("files")?;
        let became: Vec<_> = files.iter().map(|file| &file["store_outcome"]).collect();
        assert_eq!(became, ["stored", "deduplicated"]);
    }
    Ok(())
}

/// A board keeps its posts, so a list without one is the site not answering us: it is no "nothing new", and no post is told.
#[tokio::test]
async fn a_list_that_is_empty_or_asks_to_sign_in_fails_the_run_and_lands_nothing(
) -> anyhow::Result<()> {
    let (sales, notices) = (
        "industrial_land_sale_notice_detail",
        "industrial_complex_notice_detail",
    );
    let kicox = r#"<table class="board"><tbody></tbody></table>"#;
    let factoryon = r#"<table class="cellType_b"><tbody></tbody></table>"#;
    let ilis = r#"{"code": 200, "result": {"cnt": 0, "dataList": []}}"#;
    for (source, slug, empty) in [
        ("kicox", sales, kicox),
        ("factoryon", sales, factoryon),
        ("ilis", sales, ilis),
        ("ilis", notices, ilis),
    ] {
        for (answer, refuses) in [(LOGIN, true), (empty, false)] {
            let mut rig = Rig::new(source, slug).await?;
            Mock::given(path(&rig.spec.datasets[slug].posts()?.list))
                .respond_with(ResponseTemplate::new(200).set_body_string(answer))
                .expect(1)
                .mount(&rig.site)
                .await;
            let (walked, lines) = rig.run("2099-01-01T03:00:00Z").await?;
            let error = walked.err().context("it is no list")?;
            assert!(is_stop(&error), "{source}: {error:#}");
            assert_eq!(is_blocked(&error), refuses, "{source}: {error:#}");
            assert!(lines.is_empty() && rig.keys.is_empty(), "{source} {slug}");
        }
    }
    Ok(())
}

/// A post that answers a login page is not read, nor what follows it.
#[tokio::test]
async fn a_post_that_asks_to_sign_in_ends_the_run_and_what_was_read_lands() -> anyhow::Result<()> {
    let mut rig = Rig::new("kicox", "industrial_land_sale_notice_detail").await?;
    let list = include_str!("../../sources/kicox/list.html");
    let post = include_str!("../../sources/kicox/post.html");
    let page = |text: &str| ResponseTemplate::new(200).set_body_string(text);
    rig.serve("/boardList/1003", page(list)).await;
    for (id, answer) in [("99902", page(post)), ("99901", page(LOGIN))] {
        Mock::given(path("/boardDetail/1003"))
            .and(query_param("bbsSeq", id))
            .respond_with(answer)
            .expect(1)
            .mount(&rig.site)
            .await;
    }
    let (walked, lines) = rig.run("2099-01-01T03:00:00Z").await?;
    let error = walked.err().context("the site refused")?;
    assert!(is_blocked(&error), "{error:#}");
    assert_eq!(ids(&lines), ["99902"]);
    Ok(())
}

#[tokio::test]
async fn a_post_or_a_file_refused_to_the_collector_is_the_last_thing_any_site_is_asked(
) -> anyhow::Result<()> {
    let of_file = json!({"real_file_name": "f", "file_path": "/up/1", "use_yn": "Y"});
    let post = json!({"result": {"saveFiles": [of_file]}});
    let post = ResponseTemplate::new(200).set_body_json(&post);
    let no = ResponseTemplate::new(403);
    let login = ResponseTemplate::new(200).set_body_string(LOGIN);
    for (post, file, files_asked) in [
        (no.clone(), no.clone(), 0),
        (login.clone(), no.clone(), 0),
        (post.clone(), no, 1),
        (post, login, 1),
    ] {
        let mut rig = Rig::new("ilis", "industrial_complex_notice_detail").await?;
        let list = json!({"result": {"dataList": [{"ref_seq": 99_002}, {"ref_seq": 99_001}]}});
        let list = ResponseTemplate::new(200).set_body_json(&list);
        let asked = |by: &'static str, at: &'static str, answer: ResponseTemplate, times: u64| {
            Mock::given(method(by))
                .and(path(at))
                .respond_with(answer)
                .expect(times)
                .mount(&rig.site)
        };
        asked("POST", "/il/danref/list.do", list, 1).await;
        asked("GET", "/il/danref/det.do/99002", post.clone(), 1).await;
        asked("GET", "/il/danref/det.do/99001", post, 0).await;
        asked("GET", "/cmm/file/download", file, files_asked).await;
        let (walked, _) = rig.run("2099-01-01T03:00:00Z").await?;
        let error = walked.err().context("the site refused")?;
        assert!(is_blocked(&error), "{error:#}");
    }
    Ok(())
}
