//! The fixtures are synthetic (ids `999…`, `가상` names, 2099 dates, a reserved host): the shapes
//! measured 2026-11-22 on the ILIS list and detail, the KICOX board and post pages, and the LH usage
//! guides' answer examples.

use std::time::Duration;

use anyhow::Context;
use chrono::TimeZone;
use serde_json::{json, Map, Value as JsonValue};
use tokio::time::Instant;

use super::{
    batch_file_id, factoryon, fingerprint, ilis, kicox, lane_contract, last_read_rows, last_reads,
    lh, list_file_id, owes, plan, walk_done, within_stall, Blocked, FileRequest, Listed, Source,
};

const KICOX_LIST: &str = include_str!("fixtures/kicox_list.html");
const KICOX_POST: &str = include_str!("fixtures/kicox_post.html");
const FACTORYON_LIST: &str = include_str!("fixtures/factoryon_list.html");
const FACTORYON_POST: &str = include_str!("fixtures/factoryon_post.html");

fn row(value: JsonValue) -> anyhow::Result<Map<String, JsonValue>> {
    value.as_object().cloned().context("a row is an object")
}

fn source_rules<T: serde::de::DeserializeOwned>(source: Source) -> anyhow::Result<T> {
    Ok(serde_json::from_value(
        lane_contract()?.source_json(source)?.clone(),
    )?)
}

#[test]
fn every_source_of_the_lane_contract_parses_into_its_client() -> anyhow::Result<()> {
    let contract = lane_contract()?;
    for source in [Source::Factoryon, Source::Ilis, Source::Kicox, Source::Lh] {
        let common = contract.common(source)?;
        collection_domain::source_slug(&common.provider, &common.detail_dataset_slug)?;
        assert!(!contract.fingerprint_fields(source)?.is_empty());
        assert!(contract.recent_pages(source)? >= 1);
        // The sources that take notices down or change their statuses keep their list answers.
        assert_eq!(
            contract.keeps_list(source)?,
            matches!(source, Source::Ilis | Source::Lh)
        );
        super::client_for(&contract, source)?;
    }
    assert!(contract.full_walk_hour_utc < 24 && contract.retry_after_hours > 0);
    // Every source asks one request after another at its adaptive rate (the owner's
    // 2026-11-23 rule): no source names a spacing. Factory-on is never walked
    // whole again and sends a generic user agent (§8).
    let raw: JsonValue = serde_json::from_str(super::CONTRACT_JSON)?;
    assert!(raw.get("request_spacing_ms").is_none());
    for source in [Source::Factoryon, Source::Ilis, Source::Kicox, Source::Lh] {
        assert!(
            contract
                .source_json(source)?
                .get("request_spacing_ms")
                .is_none(),
            "{source:?} names a spacing"
        );
    }
    assert!(!contract.walks_whole(Source::Factoryon)?);
    assert!(contract.walks_whole(Source::Kicox)?);
    // Nothing caps a run's count or time; the stall window is its one bound besides the unit's limit.
    assert_eq!(contract.stall()?.as_secs(), contract.stall_minutes * 60);
    assert_eq!(Source::parse("kicox")?, Source::Kicox);
    assert!(Source::parse("lh-web").is_err());
    Ok(())
}

// No assertion races two timers: a step either is done when first asked or never ends, so the answer
// is the window's alone. A 1 ms sleep against an already closed window finished first on a busy
// runner (the flake after #1656).
#[tokio::test]
async fn a_notice_that_outlasts_what_is_left_of_the_stall_window_is_the_run_stalling(
) -> anyhow::Result<()> {
    let stall = Duration::from_millis(10);
    let settled_at = Instant::now();
    assert_eq!(
        within_stall(settled_at, stall, async { 7 }).await.ok(),
        Some(7)
    );
    let never = std::future::pending::<()>();
    assert!(within_stall(settled_at, stall, never).await.is_err());
    // The window runs from the last thing settled, not from the notice's own start: one settled a
    // whole window ago has nothing left, however wide the window is.
    let wide = Duration::from_secs(1);
    let long_ago = Instant::now()
        .checked_sub(wide)
        .context("the clock is younger than the window")?;
    let never = std::future::pending::<()>();
    assert!(within_stall(long_ago, wide, never).await.is_err());
    Ok(())
}

#[test]
fn a_fingerprint_hashes_the_named_fields_in_order_and_nothing_else() {
    let fields = ["title".to_owned(), "sk_cnt".to_owned()];
    let one = json!({"title": "가상 공고", "sk_cnt": 2, "rn": 1, "hit_cnt": 5});
    let renumbered = json!({"title": "가상 공고", "sk_cnt": 2, "rn": 9, "hit_cnt": 7});
    let changed = json!({"title": "가상 공고", "sk_cnt": 3, "rn": 1});
    assert_eq!(
        fingerprint(&one, &fields),
        fingerprint(&renumbered, &fields)
    );
    assert_ne!(fingerprint(&one, &fields), fingerprint(&changed, &fields));
    assert_ne!(
        fingerprint(&one, &fields),
        fingerprint(&one, &["sk_cnt".to_owned(), "title".to_owned()])
    );
}

#[test]
fn the_last_read_of_each_notice_of_the_source_decides_whether_it_is_owed() -> anyhow::Result<()> {
    let rows = [
        row(
            json!({"notice_source": "ilis", "notice_id": "1", "list_fingerprint": "a", "read_outcome": "read", "source_snapshot_id": "20990101T000000Z", "source_line_number": 1}),
        )?,
        // A later read of the same notice that did not settle it: it is owed again, once a day.
        row(
            json!({"notice_source": "ilis", "notice_id": "1", "list_fingerprint": "a", "read_outcome": "incomplete", "source_snapshot_id": "20990102T000000Z", "source_line_number": 1}),
        )?,
        row(
            json!({"notice_source": "ilis", "notice_id": "2", "list_fingerprint": "b", "read_outcome": "read", "source_snapshot_id": "20990102T000000Z", "source_line_number": 2}),
        )?,
        // The provider said it is not there: settled.
        row(
            json!({"notice_source": "ilis", "notice_id": "4", "list_fingerprint": "d", "read_outcome": "gone", "source_snapshot_id": "20990102T000000Z", "source_line_number": 3}),
        )?,
        // Another source's read of the same id is not this source's.
        row(
            json!({"notice_source": "kicox", "notice_id": "3", "list_fingerprint": "c", "read_outcome": "read", "source_snapshot_id": "20990102T000000Z", "source_line_number": 3}),
        )?,
        // Read before the cap grew with a file left out (over the old cap): asked again once; a
        // read after it that still left one out is settled.
        row(
            json!({"notice_source": "ilis", "notice_id": "5", "list_fingerprint": "e", "read_outcome": "read", "file_count": 2, "files_stored": 1, "source_snapshot_id": "20990101T000000Z", "source_line_number": 4}),
        )?,
        row(
            json!({"notice_source": "ilis", "notice_id": "6", "list_fingerprint": "f", "read_outcome": "read", "file_count": 2, "files_stored": 1, "source_snapshot_id": "20990103T000000Z", "source_line_number": 5}),
        )?,
        row(
            json!({"notice_source": "ilis", "notice_id": "7", "list_fingerprint": "g", "read_outcome": "read", "file_count": 2, "files_stored": 2, "source_snapshot_id": "20990101T000000Z", "source_line_number": 6}),
        )?,
    ];
    let cap_since = chrono::Utc
        .with_ymd_and_hms(2099, 1, 2, 12, 0, 0)
        .single()
        .context("an instant")?;
    let last = last_reads(rows.iter(), Source::Ilis, cap_since);
    assert_eq!(last.len(), 6);
    let at = |hour| {
        chrono::Utc
            .with_ymd_and_hms(2099, 1, 2, hour, 0, 0)
            .single()
            .context("an instant")
    };
    // Failed an hour ago: not yet; a day after that run: asked again.
    assert!(!owes(last.get("1"), "a", at(1)?, 24));
    assert!(owes(
        last.get("1"),
        "a",
        at(0)? + chrono::Duration::hours(24),
        24
    ));
    assert!(!owes(last.get("2"), "b", at(1)?, 24));
    assert!(!owes(last.get("4"), "d", at(1)?, 24));
    // The provider changed the notice's list fields: it is read again at once.
    assert!(owes(last.get("2"), "b2", at(1)?, 24));
    assert!(owes(last.get("3"), "c", at(1)?, 24));
    assert!(owes(None, "a", at(1)?, 24));
    assert!(owes(last.get("5"), "e", at(1)?, 24));
    assert!(!owes(last.get("6"), "f", at(1)?, 24));
    assert!(!owes(last.get("7"), "g", at(1)?, 24));
    assert!(walk_done(5, Some(5)) && !walk_done(4, Some(5)) && walk_done(0, None));
    assert!(last_reads(rows.iter(), Source::Lh, cap_since).is_empty());
    Ok(())
}

#[test]
fn a_taken_down_ilis_notice_answers_code_400_and_no_result() {
    // Measured 2026-11-22 (par_seq 832): HTTP 200, this body.
    assert_eq!(
        ilis::gone_code(&json!({"code": 400, "msg": "요청처리를 실패하였습니다.", "result": null})),
        Some(400)
    );
    assert_eq!(ilis::gone_code(&json!({"code": 200, "result": null})), None);
    assert_eq!(ilis::gone_code(&json!({"code": 500})), None);
}

#[test]
fn the_ilis_list_is_read_newest_first_and_a_detail_names_its_files() -> anyhow::Result<()> {
    let rules: ilis::Rules = source_rules(Source::Ilis)?;
    let answer = json!({"code": 200, "result": {"cnt": 3, "dataList": [
        {"par_seq": 99901, "title": "가상 공고 1"},
        {"par_seq": "99910", "title": "가상 공고 10"},
        {"par_seq": 99902, "title": "가상 공고 2"},
        {"title": "번호 없는 줄"}
    ]}});
    let page = ilis::list_page(&rules.list, &answer)?;
    assert_eq!(
        page.rows
            .iter()
            .map(|listed| listed.id.as_str())
            .collect::<Vec<_>>(),
        ["99910", "99902", "99901"]
    );
    assert_eq!((page.total, page.last), (Some(3), true));

    let detail = json!({"code": 200, "result": {"par_seq": 99901, "saveFiles": [
        {"file_path": "/smUpload/209901", "real_file_name": "00000000-0000-4000-8000-000000000001", "file_name": "붙임01. 공고문", "file_extension": ".pdf", "file_size": 514611, "use_yn": "Y"},
        {"file_path": "/smUpload/209901", "real_file_name": "00000000-0000-4000-8000-000000000002", "file_name": "내린 파일", "file_size": "12", "use_yn": "N"},
        {"file_name": "이름만 있는 파일", "use_yn": "Y"}
    ]}});
    let files = ilis::files_of("https://ilis.example.invalid", &rules, &detail);
    assert_eq!(files.len(), 3);
    assert_eq!(files[0].title.as_deref(), Some("붙임01. 공고문"));
    assert_eq!(files[0].provider_file_size, Some(514_611));
    assert_eq!(
        files[0].request,
        Some(FileRequest::IlisQuery(vec![
            (
                "real_file_name".to_owned(),
                "00000000-0000-4000-8000-000000000001".to_owned()
            ),
            ("file_path".to_owned(), "/smUpload/209901".to_owned()),
        ]))
    );
    assert_eq!(
        files[0].source_url.as_deref(),
        Some("https://ilis.example.invalid/cmm/file/download?real_file_name=00000000-0000-4000-8000-000000000001&file_path=%2FsmUpload%2F209901")
    );
    assert!(!files[0].withdrawn && files[1].withdrawn);
    assert_eq!(files[1].provider_file_size, Some(12));
    assert!(files[2].request.is_none() && files[2].source_url.is_none());
    Ok(())
}

#[test]
fn a_kicox_board_page_lists_its_posts_and_a_post_page_names_its_files() -> anyhow::Result<()> {
    let rules: kicox::Rules = source_rules(Source::Kicox)?;
    let patterns = kicox::Patterns::new()?;
    let page = kicox::list_page(&patterns, &rules.list, 1, KICOX_LIST);
    assert_eq!(
        page.rows,
        [
            Listed {
                id: "99902".to_owned(),
                row: json!({"bbs_seq": "99902", "title": "가상일반산업단지 산업시설용지 2차 분양공고", "registered_on": "2099-01-02", "has_attachment": true, "views": "38"}),
            },
            Listed {
                id: "99901".to_owned(),
                row: json!({"bbs_seq": "99901", "title": "가상 지원센터 & 사무실 임대 공고", "registered_on": "2099-01-01", "has_attachment": false, "views": "7"}),
            },
        ]
    );
    assert_eq!(page.total, Some(1013));
    assert!(!page.last);
    // Page 102 of ten rows covers 1,013 posts.
    assert!(kicox::list_page(&patterns, &rules.list, 102, KICOX_LIST).last);
    // The views are not part of what a read is recorded against.
    let fields = lane_contract()?.fingerprint_fields(Source::Kicox)?;
    let mut viewed = page.rows[0].row.clone();
    viewed["views"] = json!("39");
    assert_eq!(
        fingerprint(&page.rows[0].row, &fields),
        fingerprint(&viewed, &fields)
    );

    let files = kicox::files_of(&patterns, &rules, KICOX_POST)?;
    assert_eq!(files.len(), 3);
    assert_eq!(
        files[0].title.as_deref(),
        Some("01. 분양공고문.pdf [pdf, 590 KB]")
    );
    assert_eq!(
        files[0].provider_file_id.as_deref(),
        Some("99999/0f0e0d0c-0b0a-4999-8999-000000000001")
    );
    assert_eq!(
        files[0].request,
        Some(FileRequest::Url(
            "https://www.kicox.or.kr/api/fnFile/commonFileDownload/99999/0f0e0d0c-0b0a-4999-8999-000000000001".to_owned()
        ))
    );
    assert_eq!(
        files[1].title.as_deref(),
        Some("02. 신청서.hwp [hwp, 31 KB]")
    );
    assert!(files[2].request.is_none());
    // A page without a post (an error page) is not a read.
    assert!(kicox::files_of(&patterns, &rules, KICOX_LIST).is_err());
    Ok(())
}

#[test]
fn a_factoryon_page_lists_its_notices_and_a_page_that_is_not_one_stops_the_run(
) -> anyhow::Result<()> {
    let rules: factoryon::Rules = source_rules(Source::Factoryon)?;
    let patterns = factoryon::Patterns::new()?;
    let page = factoryon::list_page(&patterns, &rules.list, FACTORYON_LIST)?;
    assert_eq!(
        page.rows
            .iter()
            .map(|listed| listed.id.as_str())
            .collect::<Vec<_>>(),
        ["99902", "99901"]
    );
    assert_eq!(
        page.rows[0].row,
        json!({"bbs_sn": "99902", "number": "1012", "kind": "처분신청", "title": "가상일반산업단지 처분신청 용지 매각 공고", "publisher": "가상특별자치시", "notice_date": "2099-01-02", "has_attachment": true, "period": "2099-01-10~2099-01-11"})
    );
    assert_eq!(page.rows[1].row["has_attachment"], json!(false));
    // Fewer rows than a page holds: the last page.
    assert_eq!((page.total, page.last), (Some(1012), true));

    let files = factoryon::files_of(&patterns, &rules, FACTORYON_POST)?;
    assert_eq!(
        files.len(),
        2,
        "the link to another host is not an attachment"
    );
    assert_eq!(files[0].title.as_deref(), Some("가상 공고문.pdf"));
    assert_eq!(
        files[0].provider_file_id.as_deref(),
        Some("99999000000000001/1")
    );
    assert_eq!(
        files[1].request,
        Some(FileRequest::Url(
            "https://www.factoryon.go.kr/bbs/atchFileDownload.do?atchmnflSn=2&atchmnflManageNo=99999000000000001".to_owned()
        ))
    );
    // A block or error page is not a failed read: the run stops.
    let not_a_list = factoryon::list_page(&patterns, &rules.list, FACTORYON_POST);
    assert!(not_a_list.is_err_and(|error| error.downcast_ref::<Blocked>().is_some()));
    let not_a_notice = factoryon::files_of(&patterns, &rules, FACTORYON_LIST);
    assert!(not_a_notice.is_err_and(|error| error.downcast_ref::<Blocked>().is_some()));
    Ok(())
}

#[test]
fn an_lh_answer_lists_notices_files_on_its_host_only_and_a_refusal_is_named() -> anyhow::Result<()>
{
    let rules: lh::Rules = source_rules(Source::Lh)?;
    let list = json!([
        {"dsSch": [{"PAN_ST_DT": "20990101", "PAGE": "1", "PG_SZ": "100"}]},
        {"resHeader": [{"SS_CODE": "Y", "RS_DTTM": "20990102000000"}],
         "dsList": [
            {"PAN_ID": "9999999902", "PAN_NM": "가상 산업시설용지 공급 공고", "UPP_AIS_TP_CD": "01", "AIS_TP_CD": "99", "SPL_INF_TP_CD": "999", "CCR_CNNT_SYS_DS_CD": "99", "PAN_SS": "공고중", "ALL_CNT": "2"},
            {"PAN_ID": "9999999901", "PAN_NM": "가상 지원시설용지 공급 공고", "UPP_AIS_TP_CD": "01", "SPL_INF_TP_CD": "999", "CCR_CNNT_SYS_DS_CD": "99", "ALL_CNT": "2"}
         ]}
    ]);
    let page = lh::list_page(&rules, 1, &list)?;
    assert_eq!(
        page.rows
            .iter()
            .map(|listed| listed.id.as_str())
            .collect::<Vec<_>>(),
        ["9999999902", "9999999901"]
    );
    assert_eq!((page.total, page.last), (Some(2), true));
    assert_eq!(
        lh::notice_params(&page.rows[0])?,
        [
            ("SPL_INF_TP_CD", "999"),
            ("CCR_CNNT_SYS_DS_CD", "99"),
            ("PAN_ID", "9999999902"),
            ("UPP_AIS_TP_CD", "01"),
            ("AIS_TP_CD", "99"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
    );
    assert_eq!(lh::notice_params(&page.rows[1])?.len(), 4);
    assert!(lh::list_page(&rules, 1, &json!([{"resHeader": [{"SS_CODE": "N"}]}])).is_err());

    let detail = json!([
        {"dsSch": [{"PAN_ID": "9999999902"}]},
        {"dsAhflInfo": [
            {"CMN_AHFL_NM": "가상공고문.pdf", "AHFL_URL": "https://apply.lh.or.kr/lhapply/lhFile.do?fileid=99999901", "SL_PAN_AHFL_DS_CD_NM": "공고문(PDF)"},
            {"CMN_AHFL_NM": "다른곳.pdf", "AHFL_URL": "https://elsewhere.example.invalid/f?fileid=1"}
         ],
         "resHeader": [{"SS_CODE": "Y"}]}
    ]);
    let files = lh::files_of(&rules, &detail);
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].provider_file_id.as_deref(), Some("99999901"));
    assert!(matches!(files[0].request, Some(FileRequest::Url(_))));
    // Recorded, never asked: a response cannot send the collector to another host.
    assert!(files[1].request.is_none() && files[1].source_url.is_some());

    let codes = rules.refusal_codes.clone();
    assert_eq!(
        lh::refusal(&codes, "<OpenAPI_ServiceResponse><cmmMsgHeader><returnAuthMsg>SERVICE_KEY_IS_NOT_REGISTERED_ERROR</returnAuthMsg></cmmMsgHeader></OpenAPI_ServiceResponse>").as_deref(),
        Some("SERVICE_KEY_IS_NOT_REGISTERED_ERROR")
    );
    assert_eq!(
        lh::refusal(&codes, "[{\"resHeader\":[{\"SS_CODE\":\"Y\"}]}]"),
        None
    );
    Ok(())
}

#[test]
fn a_batch_lands_under_a_content_qualified_key() -> anyhow::Result<()> {
    let at = chrono::Utc
        .with_ymd_and_hms(2099, 1, 2, 3, 4, 5)
        .single()
        .context("an instant")?;
    let id = batch_file_id("industrial_land_sale_notice_detail", 7);
    assert_eq!(id, "industrial-land-sale-notice-detail-007");
    assert_eq!(
        list_file_id("industrial_land_sale_notice_list", 3),
        "industrial-land-sale-notice-list-0003"
    );
    let planned = plan(
        "kicox.or.kr",
        "industrial_land_sale_notice_detail",
        "detail",
        &id,
        &format!("{id}.gz"),
        b"{}\n".to_vec(),
        "application/gzip",
        foundation_shared_kernel::ids::IngestionRunId::new(uuid::Uuid::nil()),
        at,
    )?;
    let key = planned.object_key.as_str();
    assert!(
        key.contains("kicoxorkr__industrial_land_sale_notice_detail"),
        "{key}"
    );
    assert_eq!(
        collection_domain::bronze_content_object_key_checksum(key),
        Some(planned.checksum_sha256.as_str())
    );
    assert!(
        collection_domain::run_stamp_range(key).is_none(),
        "the key carries no run stamp: {key}"
    );
    Ok(())
}

/// On the Lakekeeper catalog the last reads come from DuckDB: one source's rows,
/// with the columns' JSON types [`last_reads`] reads (text, whole numbers).
#[test]
fn duckdb_rows_read_as_the_scan_s_rows() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = foundation_publisher_silver::duckdb_parquet_stage::DuckDbParquetStage::open(
        directory.path(),
    )?;
    stage.connection().execute_batch(
        "CREATE TABLE reads AS SELECT * FROM (VALUES \
         ('ilis', 'N-1', 'fp-1', '20261101T000000Z', 1, 'read', 2, 2, TIMESTAMPTZ '2026-11-01 00:00:00+00'), \
         ('kicox', 'K-1', 'fp-9', '20261101T000000Z', 1, 'failed', NULL, NULL, TIMESTAMPTZ '2026-11-01 00:00:00+00')) \
         t(notice_source, notice_id, list_fingerprint, source_snapshot_id, source_line_number, read_outcome, \
         file_count, files_stored, requested_at_utc)",
    )?;
    let rows = last_read_rows(&stage, "reads", Source::Ilis)?;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].get("notice_id"), Some(&json!("N-1")));
    assert_eq!(rows[0].get("source_line_number"), Some(&json!(1)));
    assert_eq!(rows[0].get("file_count"), Some(&json!(2)));
    let cap_since = chrono::Utc
        .with_ymd_and_hms(2026, 1, 1, 0, 0, 0)
        .single()
        .context("instant")?;
    let last = last_reads(rows.iter(), Source::Ilis, cap_since);
    let read = last.get("N-1").context("N-1 was read")?;
    assert!(read.settled);
    assert_eq!(read.print, "fp-1");
    Ok(())
}

/// Both clocks out of a line, so that two reads of one site compare byte for byte.
pub(crate) fn timeless(mut line: JsonValue) -> String {
    line["requested_at_utc"] = json!("at");
    let files =
        match line["body"]["result"]["saveFiles"].is_array() && line.get("attachments").is_none() {
            true => &mut line["body"]["result"]["saveFiles"],
            false => &mut line["attachments"],
        };
    for file in files.as_array_mut().into_iter().flatten() {
        if file.get("fetched_at_utc").is_some() {
            file["fetched_at_utc"] = json!("at");
        }
    }
    line.to_string()
}

/// What one run of the engine lands of `slug`: its lines, and the keys and bytes of its objects and its list's.
pub(crate) async fn engine(
    name: &str,
    slug: &str,
    site: &str,
) -> anyhow::Result<(Vec<JsonValue>, Vec<(String, Vec<u8>)>)> {
    use std::io::Read as _;

    use collect::{
        bronze::Bronze, http::Http, media_store::MediaStore, mode::posts, seen::Seen, sources,
    };
    use foundation_outbox::{FileObjectStorage, ObjectStorageService as _};
    use foundation_publisher_collection::recording_ledger::RecordingLedger;

    let (mut spec, make) = sources::named(name)?;
    site.clone_into(&mut spec.base_url);
    spec.media.as_mut().context("media")?.host = "127.0.0.1".to_owned();
    let dataset = &spec.datasets[slug];
    let posts = dataset.posts()?;
    let list = &spec.datasets[posts.kept_in.as_deref().unwrap_or(slug)];
    let http = Http::new(&spec, site)?;
    let root = tempfile::tempdir()?;
    let storage = FileObjectStorage::new(root.path())?;
    let (ledger, lists) = (RecordingLedger::default(), RecordingLedger::default());
    let at = chrono::Utc::now();
    let mut out = Bronze::new(&spec, dataset, Seen::nothing(slug), &ledger, &storage, at);
    out.media = Some(MediaStore::of(&storage));
    let mut kept = Bronze::new(&spec, list, Seen::nothing("list"), &lists, &storage, at);
    let kept = posts.kept_in.is_some().then_some(&mut kept);
    posts::walk(
        make.board(dataset, at)?.as_ref(),
        posts,
        &http,
        &mut out,
        kept,
    )
    .await?;
    let (mut lines, mut objects) = (Vec::new(), Vec::new());
    for (place, object) in ledger
        .objects()?
        .into_iter()
        .chain(lists.objects()?)
        .enumerate()
    {
        let key = object.object_key.as_str().to_owned();
        let bytes = storage.read_object_bytes(&key).await?;
        if place == 0 {
            let mut text = String::new();
            flate2::read::MultiGzDecoder::new(bytes.as_slice()).read_to_string(&mut text)?;
            for line in text.lines() {
                lines.push(serde_json::from_str(line)?);
            }
        }
        objects.push((key, bytes));
    }
    Ok((lines, objects))
}

/// The old collectors and the engine read one site, and land the same lines and the same list. Temporary.
#[tokio::test]
async fn the_engine_lands_what_the_old_sale_notice_collectors_landed() -> anyhow::Result<()> {
    use collect::media_store::MediaStore;
    use foundation_outbox::FileObjectStorage;
    use foundation_shared_kernel::ids::IngestionRunId;
    use outbound_http_infrastructure::ProviderRate;
    use wiremock::{
        matchers::{method, path, path_regex, query_param},
        Mock, MockServer, ResponseTemplate,
    };

    let site = MockServer::start().await;
    let html = |text: &str| ResponseTemplate::new(200).set_body_string(text);
    let pdf = b"%PDF-1.7 synthetic".to_vec();
    for (at, answer) in [
        ("/bbs/lttotNdDspsPblancList.do", html(FACTORYON_LIST)),
        ("/bbs/lttotNdDspsPblancDetail.do", html(FACTORYON_POST)),
        ("/boardList/1003", html(&KICOX_LIST.replace("1,013", "2"))),
        ("/boardDetail/1003", html(KICOX_POST)),
    ] {
        let mock = Mock::given(method("GET")).and(path(at));
        mock.respond_with(answer).mount(&site).await;
    }
    Mock::given(path("/bbs/atchFileDownload.do"))
        .and(query_param("atchmnflSn", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(pdf.clone()))
        .mount(&site)
        .await;
    Mock::given(path("/bbs/atchFileDownload.do"))
        .and(query_param("atchmnflSn", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"no known format".to_vec()))
        .mount(&site)
        .await;
    Mock::given(path_regex("^/api/fnFile/commonFileDownload/.*1$"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(pdf.clone()))
        .mount(&site)
        .await;
    Mock::given(path_regex("^/api/fnFile/commonFileDownload/.*2$"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&site)
        .await;
    // Bodies no serializer writes: the kept list is the provider's bytes.
    let list = "{ \"code\" : 200,\n \"result\": {\"cnt\": 3, \"dataList\": [\
        {\"par_seq\": 99901, \"title\": \"가상 공고 1\", \"par_dtm\": \"2099-01-01\", \"open_yn\": \"Y\", \"sk_cnt\": 2, \"rn\": 3},\
        {\"par_seq\": \"99910\", \"title\": \"가상 공고 10\", \"danji_nm\": \"가상단지\", \"rn\": 1},\
        {\"par_seq\": 99902, \"title\": \"가상 공고 2\", \"par_type\": null, \"rn\": 2} ]}}\n";
    Mock::given(method("POST"))
        .and(path("/il/parcel/list.do"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(list, "application/json"))
        .mount(&site)
        .await;
    let files = json!([
        {"file_path": "/up/1", "real_file_name": "f-1", "file_name": "가상 공고문", "file_size": 514_611, "use_yn": "Y"},
        {"file_path": "/up/1", "real_file_name": "f-2", "file_name": "내린 파일", "file_size": "12", "use_yn": "N"},
        {"file_name": "이름만 있는 파일", "use_yn": "Y"},
        {"file_path": "/up/1", "real_file_name": "f-3", "use_yn": "Y"}
    ]);
    for (id, answer) in [
        (
            "99901",
            json!({"code": 200, "result": {"par_seq": 99_901, "saveFiles": files}}),
        ),
        (
            "99910",
            json!({"code": 400, "msg": "synthetic", "result": null}),
        ),
        ("99902", json!({"code": 200, "result": {"par_seq": 99_902}})),
    ] {
        Mock::given(path(format!("/il/parcel/det.do/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(&site)
            .await;
    }
    for (name, answer) in [
        ("f-1", ResponseTemplate::new(200).set_body_bytes(pdf)),
        ("f-3", ResponseTemplate::new(410)),
    ] {
        Mock::given(path("/cmm/file/download"))
            .and(query_param("real_file_name", name))
            .respond_with(answer)
            .mount(&site)
            .await;
    }

    let mut contract = lane_contract()?;
    for source in ["factoryon", "ilis", "kicox"] {
        contract.sources.get_mut(source).context(source)?["base_url"] = json!(site.uri());
    }
    let at = chrono::Utc::now();
    for (source, reads) in [
        (Source::Factoryon, 2),
        (Source::Kicox, 2),
        (Source::Ilis, 3),
    ] {
        let name = source.name();
        let root = tempfile::tempdir()?;
        let storage = FileObjectStorage::new(root.path())?;
        let prefix = super::media_prefix(&contract.attachments.object_prefix_from)?;
        let run = super::RunContext {
            contract: &contract,
            source,
            prefix: &prefix,
            store: Some(MediaStore::of(&storage)),
        };
        let mut asker = super::Asker {
            client: super::client_for(&contract, source)?,
            rate: ProviderRate::new(name),
        };
        let fields = contract.fingerprint_fields(source)?;
        let mut report = super::AttachmentReport::default();
        let (mut was, mut list) = (Vec::new(), None);
        for number in 1.. {
            let (page, raw) = asker.client.page(number).await?;
            list = raw.or(list);
            for listed in &page.rows {
                let print = fingerprint(&listed.row, &fields);
                let read = super::read_notice(&run, &mut asker, listed, &print, &mut report);
                was.push(timeless(read.await?.1));
            }
            if page.last {
                break;
            }
        }
        assert_eq!(was.len(), reads, "{name}");

        let slug = "industrial_land_sale_notice_detail";
        let (lines, objects) = engine(name, slug, &site.uri()).await?;
        let lines: Vec<_> = lines.into_iter().map(timeless).collect();
        assert_eq!(was, lines, "{name}");

        let common = contract.common(source)?;
        let old_key = |dataset: &str, operation: &str, id: &str, kind: &str, bytes: Vec<u8>| {
            let run = IngestionRunId::new(uuid::Uuid::nil());
            let file = format!("{id}.{kind}");
            let typed = if kind == "gz" {
                "application/gzip"
            } else {
                "application/json"
            };
            plan(
                &common.provider,
                dataset,
                operation,
                id,
                &file,
                bytes,
                typed,
                run,
                at,
            )
            .map(|plan| plan.object_key.as_str().to_owned())
        };
        let (key, bytes) = &objects[0];
        let id = batch_file_id(slug, 0);
        assert_eq!(key, &old_key(slug, "detail", &id, "gz", bytes.clone())?);
        assert_eq!(objects.len(), if source == Source::Ilis { 2 } else { 1 });
        if let Some(list) = list {
            let slug = "industrial_land_sale_notice_list";
            let id = list_file_id(slug, 1);
            let key = old_key(slug, "parcelList", &id, "json", list.clone())?;
            assert_eq!(objects[1], (key, list));
        }
    }
    Ok(())
}
