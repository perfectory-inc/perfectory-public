use std::io::Write as _;

use foundation_outbox::FileObjectStorage;
use wiremock::{
    matchers::{body_json, header, method, path},
    Mock, MockServer, ResponseTemplate,
};
use zip::{write::SimpleFileOptions, ZipWriter};

use super::*;
use crate::{complex_profile::tests_support::build_profile_workbook, received::lines_of, sources};

const LIST: &str = "industrial_complex_list";
const DETAIL: &str = "industrial_complex_detail";

/// A list's answer: its rows in the order given, numbered in that order. Synthetic codes.
fn list(rows: &[(&str, &str)]) -> JsonValue {
    let rows: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(place, (code, at))| json!({"rn": place + 1, "danji_cd": code, "danji_loc": at}))
        .collect();
    json!({"code": 200, "msg": "ok", "result": {"cnt": rows.len(), "dataList": rows}})
}

struct Rig {
    server: MockServer,
    spec: Spec,
    storage: FileObjectStorage,
    seen: Seen,
    _root: tempfile::TempDir,
}

impl Rig {
    async fn new() -> anyhow::Result<Self> {
        let server = MockServer::start().await;
        let (mut spec, _) = sources::named("ilis")?;
        spec.base_url = server.uri();
        let root = tempfile::tempdir()?;
        Ok(Self {
            server,
            spec,
            storage: FileObjectStorage::new(root.path())?,
            seen: Seen::default(),
            _root: root,
        })
    }

    /// One run of `slug`, asked by `codes`: how many failed.
    async fn run(&mut self, slug: &str, codes: &[&str]) -> anyhow::Result<usize> {
        let dataset = &self.spec.datasets[slug];
        let http = Http::new(&self.spec, &self.spec.base_url)?;
        let seen = std::mem::take(&mut self.seen);
        let mut out = Bronze::new(&self.spec, dataset, seen, &self.storage, Utc::now())?;
        let codes = codes.iter().map(|code| (*code).to_owned()).collect();
        let failed = crate::run::collect(&of_dataset(dataset, codes)?, &http, &mut out).await;
        self.seen = out.seen;
        Ok(failed.len())
    }

    /// One run of the list the site answers with `answer`.
    async fn list(&mut self, answer: &JsonValue) -> anyhow::Result<usize> {
        self.server.reset().await;
        Mock::given(method("POST"))
            .and(path("/il/danji/list.do"))
            .and(header("accept", "application/json"))
            .and(body_json(json!({"pageNo": 1, "pageSize": 2000})))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(&self.server)
            .await;
        self.run(LIST, &[]).await
    }

    async fn keys(&self) -> anyhow::Result<Vec<String>> {
        let mut keys = Vec::new();
        for slug in [LIST, DETAIL] {
            let source = self.spec.bronze_source(&self.spec.datasets[slug])?;
            let came = lines_of(&self.storage, &source).await?;
            let of_files = came
                .iter()
                .filter_map(|line| line["object"]["key"].as_str());
            keys.extend(of_files.map(str::to_owned));
        }
        Ok(keys)
    }
}

#[tokio::test]
async fn a_list_lands_when_a_row_changed_and_not_when_only_their_order_did() -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
    assert_eq!(
        rig.list(&list(&[("99999A", "가"), ("99999B", "나")]))
            .await?,
        0
    );
    assert_eq!(rig.keys().await?.len(), 1);
    assert!(rig.keys().await?[0].starts_with(
        "bronze/source=industrylandorkr__industrial_complex_list/operation=danjiList/scope=national/page-000001--sha256-"
    ));
    assert_eq!(
        rig.list(&list(&[("99999B", "나"), ("99999A", "가")]))
            .await?,
        0
    );
    assert_eq!(rig.keys().await?.len(), 1, "the same rows in another order");
    assert_eq!(
        rig.list(&list(&[("99999B", "다"), ("99999A", "가")]))
            .await?,
        0
    );
    assert_eq!(rig.keys().await?.len(), 2, "one complex moved");
    Ok(())
}

#[tokio::test]
async fn a_list_that_is_not_whole_does_not_land() -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
    let mut cut = list(&[("99999A", "가")]);
    cut["result"]["cnt"] = json!(2);
    let full = list(&vec![("99999A", "가"); 2000]);
    let renamed = json!({"code": 200, "result": {"rows": [{"danji_cd": "99999A"}]}});
    for answer in [cut, full, renamed, list(&[])] {
        assert_eq!(rig.list(&answer).await?, 1);
    }
    assert!(rig.keys().await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn each_lacking_complex_is_asked_by_its_code_and_one_without_a_record_fails_alone(
) -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
    for (code, data) in [
        ("99999A", json!({})),
        ("99999B", json!({"danji_cd": "99999B"})),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/il/danji/det/info.do/{code}")))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"result": {"data": data}})),
            )
            .mount(&rig.server)
            .await;
    }
    assert_eq!(rig.run(DETAIL, &["99999A", "99999B"]).await?, 1);
    let keys = rig.keys().await?;
    assert_eq!(keys.len(), 1);
    assert!(keys[0].starts_with(
        "bronze/source=industrylandorkr__industrial_complex_detail/operation=danjiDetInfo/complex=99999B/page-000001--sha256-"
    ));
    Ok(())
}

#[test]
fn the_codes_asked_are_the_profile_s_that_the_list_lacks() -> anyhow::Result<()> {
    let header = [
        "sta_ym",
        "krihs_irstt_code",
        "krihs_irstt_nm",
        "lrstt_ty",
        "make_sttus_nm",
        "manage_instt_nm",
        "bsms_opertn_entrps_nm",
        "appn_de",
        "compet_cnfm_de",
        "appn_ar",
    ];
    let row = |code: &'static str| {
        [
            "209901",
            code,
            "가상",
            "국가",
            "조성완료",
            "",
            "",
            "",
            "",
            "",
        ]
    };
    let rows = [
        header,
        row("99999A"),
        row("99999B"),
        row("99999C"),
        row("99999B"),
    ];
    let rows: Vec<&[&str]> = rows.iter().map(<[_; 10]>::as_slice).collect();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("TB_IRSTT_BASS_HIST.xlsx", SimpleFileOptions::default())?;
    zip.write_all(&build_profile_workbook(&rows)?)?;
    let profile = profile_codes(zip.finish()?)?;

    let list =
        json!({"at": [{"danji_cd": "99999A"}, {"danji_cd": " 99999C "}, {"danji_cd": null}]});
    let lacking = unlisted(&profile, &rows_of(&list)?);
    assert_eq!(lacking, ["99999B"]);
    assert_eq!(asked(lacking.clone(), 1)?, lacking);
    assert!(asked(lacking, 0).is_err(), "a list cut short");
    assert!(asked(vec!["../99999B".to_owned()], 1).is_err());
    Ok(())
}

fn rows_of(answer: &JsonValue) -> anyhow::Result<Vec<&JsonValue>> {
    super::rows(answer, "/at")
}
