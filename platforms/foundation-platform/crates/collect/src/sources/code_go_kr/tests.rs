use collection_domain::BronzeObject;
use foundation_outbox::FileObjectStorage;
use foundation_publisher_core::legal_dong_table::CONTRACT_JSON;
use serde_json::Value as JsonValue;
use wiremock::{
    matchers::{body_string_contains, header, method, path},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::{recording_ledger::RecordingLedger, sources, spec::Spec};

const FORM: &str = "/stdcode/regCodeL.do";

/// The page the site serves at `time`: the contract's header row, then one row per code, `<tr>` unclosed. Synthetic codes
/// under 99.
fn page(codes: std::ops::Range<usize>, time: &str) -> anyhow::Result<String> {
    let contract: JsonValue = serde_json::from_str(CONTRACT_JSON)?;
    let head: String = contract["full_table"]["headers"]
        .as_array()
        .context("headers")?
        .iter()
        .map(|name| format!("<td>{}</td>", name.as_str().unwrap_or_default()))
        .collect();
    let rows: String = codes
        .map(|number| {
            format!(
                "<tr><td>99{number:08}</td><td>합성도 가상{number}</td><td>현존</td><td>9900000000</td><td>01</td>\
                 <td>20990101</td><td></td><td></td><td>가상{number}</td><td></td><td></td>\n"
            )
        })
        .collect();
    Ok(format!(
        "<html><!-- {time} --><table><thead><tr>{head}</tr></thead>\n{rows}</table></html>"
    ))
}

struct Rig {
    server: MockServer,
    spec: Spec,
    storage: FileObjectStorage,
    ledger: RecordingLedger,
    seen: Option<Seen>,
    _root: tempfile::TempDir,
}

impl Rig {
    async fn new() -> anyhow::Result<Self> {
        let server = MockServer::start().await;
        let (mut spec, _) = sources::named("code-go-kr")?;
        spec.base_url = server.uri();
        let root = tempfile::tempdir()?;
        Ok(Self {
            server,
            seen: Some(Seen::nothing("codegokr__legal_dong_code")),
            storage: FileObjectStorage::new(root.path())?,
            ledger: RecordingLedger::default(),
            spec,
            _root: root,
        })
    }

    async fn regions(&self, seen: Seen) -> anyhow::Result<Regions> {
        regions_of(&self.spec, seen, &self.ledger, &self.storage, Utc::now()).await
    }

    /// One run at `at` against a site that answers `changes` and `table`: whether each was asked, and what failed.
    async fn run(&mut self, at: &str, changes: &str, table: &str) -> anyhow::Result<(usize, bool)> {
        self.server.reset().await;
        let answer = |page: &str| ResponseTemplate::new(200).set_body_string(page);
        Mock::given(method("GET"))
            .and(path(FORM))
            .respond_with(
                answer("the form").insert_header("set-cookie", "JSESSIONID=synthetic; Path=/"),
            )
            .mount(&self.server)
            .await;
        // Every answer needs the session and the page it was asked from.
        let asked = || {
            Mock::given(method("POST"))
                .and(path(FORM))
                .and(header("cookie", "JSESSIONID=synthetic"))
                .and(header("referer", format!("{}{FORM}", self.server.uri())))
                .and(body_string_contains("disuseAt=ALL"))
        };
        asked()
            .and(body_string_contains("stdate="))
            .and(body_string_contains("enddate=9999-12-31"))
            .respond_with(answer(changes))
            .with_priority(1)
            .mount(&self.server)
            .await;
        asked()
            .respond_with(answer(table))
            .mount(&self.server)
            .await;
        let dataset = &self.spec.datasets["legal_dong_code"];
        let http = Http::new(&self.spec, &self.spec.base_url)?;
        let mut out = Bronze::new(
            &self.spec,
            dataset,
            self.seen.take().context("the run before")?,
            &self.ledger,
            &self.storage,
            DateTime::parse_from_rfc3339(at)?.to_utc(),
        );
        let failed = crate::run::collect(&of_dataset(dataset)?, &http, &mut out).await;
        self.seen = Some(out.seen);
        let posts = self
            .server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|request| request.method.as_str() == "POST")
            .count();
        Ok((posts, failed.is_empty()))
    }

    fn landed(&self) -> anyhow::Result<Vec<BronzeObject>> {
        Ok(self.ledger.objects()?)
    }
}

#[tokio::test]
async fn the_table_lands_once_and_its_changes_confirm_it_for_a_week() -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
    let changes = page(7..9, "")?;
    // Nothing is known yet: the table is read, and lands.
    let table = page(0..1_000, "one")?;
    assert_eq!(
        rig.run("2099-03-01T05:15:00Z", &changes, &table).await?,
        (2, true)
    );
    let landed = rig.landed()?;
    assert_eq!(landed.len(), 1);
    let sha256 = format!("{:x}", Sha256::digest(table.as_bytes()));
    assert_eq!(
        landed[0].object_key.as_str(),
        format!("bronze/source=codegokr__legal_dong_code/operation=regCodeL/regcode--sha256-{sha256}.html")
    );
    assert_eq!(landed[0].provider_file_id.as_deref(), Some("regcode"));
    // The same changes confirm it alone, for as long as their first day is kept.
    for day in ["02", "07"] {
        let at = format!("2099-03-{day}T05:15:00Z");
        assert_eq!(rig.run(&at, &changes, "").await?, (1, true), "{at}");
    }
    // A new day reads the table again: the same rows on a page made later are the landed table.
    let later = page(0..1_000, "two")?;
    assert_eq!(
        rig.run("2099-03-08T05:15:00Z", &changes, &later).await?,
        (2, true)
    );
    assert_eq!(rig.landed()?.len(), 1);
    assert_eq!(
        rig.run("2099-03-09T05:15:00Z", &changes, "").await?,
        (1, true)
    );
    Ok(())
}

#[tokio::test]
async fn another_answer_reads_the_table_and_a_shrunk_one_is_refused() -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
    let (none, one) = (page(0..0, "")?, page(1_000..1_001, "")?);
    rig.run("2099-03-01T05:15:00Z", &none, &page(0..1_000, "")?)
        .await?;
    let grown = page(0..1_001, "")?;
    // A table that lost half its codes is no table, and the next run asks again.
    assert_eq!(
        rig.run("2099-03-02T05:15:00Z", &one, &page(0..500, "")?)
            .await?,
        (2, false)
    );
    assert_eq!(rig.landed()?.len(), 1);
    assert_eq!(
        rig.run("2099-03-02T06:15:00Z", &one, &grown).await?,
        (2, true)
    );
    assert_eq!(rig.landed()?.len(), 2);
    Ok(())
}

#[test]
fn the_day_asked_from_is_the_site_s_and_is_kept_a_week() -> anyhow::Result<()> {
    let (spec, _) = sources::named("code-go-kr")?;
    let Mode::Table(table) = &spec.datasets["legal_dong_code"].mode else {
        bail!("no table");
    };
    // 15:30 UTC is already the next day on the site's calendar.
    let at = DateTime::parse_from_rfc3339("2099-03-01T15:30:00Z")?.to_utc();
    let from = |confirmed| asked_from(confirmed, &table.changes, at).to_string();
    assert_eq!(from(None), "2099-01-30");
    assert_eq!(from(Some("2099-01-24 digest")), "2099-01-24");
    assert_eq!(from(Some("2099-01-23 digest")), "2099-01-30");
    Ok(())
}

#[tokio::test]
async fn the_regions_are_the_last_landed_table_s() -> anyhow::Result<()> {
    let mut rig = Rig::new().await?;
    let none = Seen::nothing("codegokr__legal_dong_code");
    assert!(rig.regions(none).await.is_err(), "no table was received");
    // One code of the 시군구 level and a 동 of it.
    let table = page(100_000..100_002, "09:00")?;
    rig.run("2026-10-29T00:10:00Z", &page(0..1, "09:00")?, &table)
        .await?;
    let seen = rig.seen.take().context("the run before")?;
    assert_eq!(rig.regions(seen).await?.sigungu, ["99001"]);
    Ok(())
}

#[test]
fn a_si_with_gu_is_asked_by_its_gu() {
    let named = |region_cd: &str, full_name: &str, status: &str| CodeRow {
        region_cd: region_cd.to_owned(),
        full_name: full_name.to_owned(),
        status: status.to_owned(),
        parent_cd: String::new(),
        rank: String::new(),
        created_date: String::new(),
        abolished_date: String::new(),
        last_work_date: String::new(),
        lowest_name: String::new(),
        jumin_cd: String::new(),
        jijuk_cd: String::new(),
    };
    let rows = [
        named("1100000000", "서울특별시", EXISTS), // 시도: not a 시군구
        named("1168000000", "서울특별시 강남구", EXISTS),
        named("1168010100", "서울특별시 강남구 역삼동", EXISTS), // a 동: not a 시군구
        named("4111000000", "경기도 수원시", EXISTS),            // has 구
        named("4111100000", "경기도 수원시 장안구", EXISTS),
        named("4111300000", "경기도 수원시 권선구", EXISTS),
        named("4115000000", "경기도 의정부시", EXISTS), // no 구
        named("4672000000", "전라남도 장흥군", "폐지"), // abolished
        named("3611000000", "세종특별자치시", EXISTS),
        // A code prefix two 군 share names no 구: 증평군 is no 구 of 영동군, and both are asked.
        named("4374000000", "충청북도 영동군", EXISTS),
        named("4374500000", "충청북도 증평군", EXISTS),
    ];
    assert_eq!(
        sigungu(&rows),
        ["11680", "36110", "41111", "41113", "41150", "43740", "43745"]
    );
}
