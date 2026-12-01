//! The daily run decides as the host's job decides (code_go_kr_legal_dong.py `probe_window`,
//! `check_probe`, `stage_handoff`), from the host's own `accepted.json`. Synthetic codes under 99.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration as StdDuration,
};

use anyhow::Context as _;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use foundation_publisher_silver::{
    code_go_kr_legal_dong_contract::CONTRACT_JSON,
    legal_dong_code_snapshot_stage::{rows_digest, FullTableContract},
};
use foundation_shared_kernel::ids::IngestionRunId;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::super::{
    manifest_object, plan, source_contract, write_local_copy, CollectConfig, Fetched,
    ManifestObject, ProviderRequestSpacing, SourceContract,
};
use super::{
    full_reconcile_due, probe_reason, probe_window, read_accepted, run, Accepted, Outcome,
};

const FORM: &str = "/stdcode/regCodeL.do";

fn at(text: &str) -> anyhow::Result<DateTime<Utc>> {
    Ok(DateTime::parse_from_rfc3339(text)?.with_timezone(&Utc))
}

fn day(text: &str) -> anyhow::Result<NaiveDate> {
    Ok(NaiveDate::parse_from_str(text, "%Y-%m-%d")?)
}

fn accepted(value: JsonValue) -> Accepted {
    value.as_object().cloned().unwrap_or_default()
}

/// The page the site serves: the contract's header row, then one row per code, `<tr>` unclosed.
fn page(rows: &[Vec<String>]) -> anyhow::Result<String> {
    let contract: JsonValue = serde_json::from_str(CONTRACT_JSON)?;
    let headers = contract["full_table"]["headers"]
        .as_array()
        .context("headers")?
        .iter()
        .map(|header| format!("<td>{}</td>", header.as_str().unwrap_or_default()))
        .collect::<String>();
    let body = rows
        .iter()
        .map(|cells| {
            let cells = cells
                .iter()
                .map(|cell| format!("<td>{cell}</td>"))
                .collect::<String>();
            format!("<tr>{cells}\n")
        })
        .collect::<String>();
    Ok(format!(
        "<html><body><table><thead><tr>{headers}</tr></thead>\n{body}</table></body></html>"
    ))
}

/// `count` synthetic codes, `first` the number of the first.
fn codes(first: usize, count: usize) -> Vec<Vec<String>> {
    (first..first + count)
        .map(|number| {
            let code = format!("99{number:08}");
            vec![
                code.clone(),
                format!("합성도 가상{number}"),
                "현존".to_owned(),
                "9900000000".to_owned(),
                "01".to_owned(),
                "20990101".to_owned(),
                String::new(),
                String::new(),
                format!("가상{number}"),
                code.clone(),
                code,
            ]
        })
        .collect()
}

/// A full table at the contract's floor, plus `extra` codes.
fn table(extra: usize) -> anyhow::Result<String> {
    let contract: JsonValue = serde_json::from_str(CONTRACT_JSON)?;
    let floor = contract["full_table"]["bounds"]["min_rows"]
        .as_u64()
        .context("min_rows")?;
    page(&codes(0, usize::try_from(floor)? + extra))
}

fn digest(page: &str) -> anyhow::Result<String> {
    Ok(rows_digest(&FullTableContract::compiled()?.parse(page)?))
}

/// The site: its form page sets a cookie; a POST with the 변경기간 field is the probe, any other
/// POST the full table.
async fn site(probe: &str, table: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(FORM))
        .respond_with(
            ResponseTemplate::new(200).insert_header("set-cookie", "JSESSIONID=synthetic; Path=/"),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(FORM))
        .and(body_string_contains("stdate="))
        .respond_with(ResponseTemplate::new(200).set_body_string(probe.to_owned()))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(FORM))
        .respond_with(ResponseTemplate::new(200).set_body_string(table.to_owned()))
        .mount(&server)
        .await;
    server
}

struct Rig {
    root: PathBuf,
    contract: SourceContract,
    config: CollectConfig,
}

impl Rig {
    fn new(server: &MockServer, state: Option<&Accepted>) -> anyhow::Result<Self> {
        let root = std::env::temp_dir().join(format!("code-go-kr-daily-{}", Uuid::new_v4()));
        let state_dir = root.join("state");
        std::fs::create_dir_all(&state_dir)?;
        if let Some(state) = state {
            std::fs::write(
                state_dir.join("accepted.json"),
                serde_json::to_string_pretty(state)?,
            )?;
        }
        Ok(Self {
            config: CollectConfig {
                base_uri: server.uri(),
                request_spacing: ProviderRequestSpacing::try_new(StdDuration::from_millis(1))?,
                live_write: true,
                output_dir: root.join("output"),
                changed_since: None,
                state_dir: Some(state_dir),
            },
            contract: source_contract()?,
            root,
        })
    }

    fn state_dir(&self) -> &Path {
        self.config.state_dir.as_deref().unwrap_or(&self.root)
    }

    /// One run; the tables it landed (a local copy, as the dry run plans it, marked written).
    async fn run(&self, now: DateTime<Utc>) -> anyhow::Result<(Outcome, Vec<Fetched>)> {
        let landed = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&landed);
        let output = self.config.output_dir.clone();
        let land = move |table: Fetched| async move {
            let plan = plan(&table, IngestionRunId::new(Uuid::new_v4()), now)?;
            let local = write_local_copy(&output, &plan)?;
            let object: ManifestObject = manifest_object(&table, &plan, local, true);
            seen.lock()
                .map_err(|_| anyhow::anyhow!("lock"))?
                .push(table);
            Ok::<_, anyhow::Error>(object)
        };
        std::fs::create_dir_all(&self.config.output_dir)?;
        let outcome = run(&self.contract, &self.config, self.state_dir(), now, land).await?;
        let landed = landed.lock().map_err(|_| anyhow::anyhow!("lock"))?.clone();
        Ok((outcome, landed))
    }

    fn accepted(&self) -> anyhow::Result<Accepted> {
        read_accepted(self.state_dir())?.context("no accepted.json")
    }
}

async fn posts(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.method.as_str() == "POST")
        .count()
}

#[test]
fn the_window_is_the_anchored_one_until_a_full_reconcile_is_owed() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let window = contract
        .full_table
        .changed_since_probe
        .as_ref()
        .context("probe")?;
    // 15:30 UTC is already the next day on the site's calendar.
    let now = at("2099-03-01T15:30:00Z")?;
    let fresh = day("2099-03-02")? - Duration::days(window.lookback_days);
    assert_eq!(probe_window(None, window, now)?, fresh);
    let anchored = |full: &str, since: &str| {
        accepted(
            json!({"table_digest": "t", "row_count": 1, "full_checked_at_utc": full,
            "probe": {"since": since, "digest": "p"}}),
        )
    };
    let held = anchored("2099-03-01T05:15:00.123456+00:00", "2099-01-27");
    assert_eq!(probe_window(Some(&held), window, now)?, day("2099-01-27")?);
    // A full run owed (or never recorded) asks a fresh window.
    let owed = anchored("2099-02-20T05:15:00+00:00", "2099-01-27");
    assert!(full_reconcile_due(&owed, window, now)?);
    assert_eq!(probe_window(Some(&owed), window, now)?, fresh);
    let never =
        accepted(json!({"table_digest": "t", "probe": {"since": "2099-01-27", "digest": "p"}}));
    assert_eq!(probe_window(Some(&never), window, now)?, fresh);
    // An anchor more than full_reconcile_days older than a fresh window is not kept.
    let stale_since = fresh - Duration::days(window.full_reconcile_days + 1);
    let stale = anchored("2099-03-01T05:15:00+00:00", &stale_since.to_string());
    assert_eq!(probe_window(Some(&stale), window, now)?, fresh);
    Ok(())
}

#[test]
fn the_probe_alone_confirms_only_the_window_and_rows_a_full_run_anchored() -> anyhow::Result<()> {
    let contract = source_contract()?;
    let window = contract
        .full_table
        .changed_since_probe
        .as_ref()
        .context("probe")?;
    let now = at("2099-03-01T05:15:00Z")?;
    let anchor = json!({"since": "2099-01-30", "digest": "p"});
    let held = |probe: JsonValue, full: &str| {
        accepted(
            json!({"table_digest": "t", "row_count": 1, "full_checked_at_utc": full, "probe": probe}),
        )
    };
    let recent = "2099-02-28T05:15:00+00:00";
    assert_eq!(
        probe_reason(None, &anchor, window, now)?,
        Some("no accepted table")
    );
    assert_eq!(
        probe_reason(Some(&held(json!({}), recent)), &anchor, window, now)?,
        Some("no anchored window")
    );
    assert_eq!(
        probe_reason(
            Some(&held(json!({"since": "2099-01-29", "digest": "p"}), recent)),
            &anchor,
            window,
            now
        )?,
        Some("window moved")
    );
    assert_eq!(
        probe_reason(
            Some(&held(json!({"since": "2099-01-30", "digest": "q"}), recent)),
            &anchor,
            window,
            now
        )?,
        Some("the site lists other changes")
    );
    assert_eq!(
        probe_reason(
            Some(&held(anchor.clone(), "2099-02-01T05:15:00+00:00")),
            &anchor,
            window,
            now
        )?,
        Some("full reconcile due")
    );
    assert_eq!(
        probe_reason(Some(&held(anchor.clone(), recent)), &anchor, window, now)?,
        None
    );
    Ok(())
}

#[tokio::test]
async fn a_confirmed_probe_asks_for_no_table_and_keeps_the_host_s_state() -> anyhow::Result<()> {
    let probe = page(&codes(7, 2))?;
    let server = site(&probe, "the table must not be asked").await;
    let now = at("2099-03-01T05:15:00Z")?;
    // The host's accepted.json, as stage_handoff wrote it (its handoff name included).
    let since = (now + Duration::hours(9)).date_naive() - Duration::days(31);
    let host = accepted(json!({
        "table_digest": "a-table", "row_count": 50_123, "handoff": "regcode-synthetic",
        "table_object_key": "bronze/source=codegokr__legal_dong_code/synthetic.html",
        "checked_at_utc": "2099-02-28T05:15:31.000001+00:00", "confirmed_by": "full",
        "full_checked_at_utc": "2099-02-28T05:15:31.000001+00:00",
        "probe": {"since": since.to_string(), "digest": digest(&probe)?},
    }));
    let rig = Rig::new(&server, Some(&host))?;
    let (outcome, landed) = rig.run(now).await?;
    assert_eq!(outcome.word(), "unchanged");
    assert!(landed.is_empty());
    assert_eq!(posts(&server).await, 1, "the probe, and no table");
    let state = rig.accepted()?;
    assert_eq!(state["confirmed_by"], "probe");
    assert_eq!(state["checked_at_utc"], "2099-03-01T05:15:00.000000+00:00");
    for kept in [
        "handoff",
        "table_digest",
        "row_count",
        "full_checked_at_utc",
        "probe",
    ] {
        assert_eq!(state[kept], host[kept], "{kept}");
    }
    assert!(outcome
        .summary_line()
        .starts_with("legal-dong-code-collect-json {"));
    Ok(())
}

#[tokio::test]
async fn the_same_rows_are_not_landed_again_and_anchor_the_probe() -> anyhow::Result<()> {
    let (probe, table) = (page(&codes(7, 2))?, table(0)?);
    let server = site(&probe, &table).await;
    let now = at("2099-03-01T05:15:00Z")?;
    // A full run before the probe existed: no anchor, so the table is fetched and compared.
    let host = accepted(
        json!({"table_digest": digest(&table)?, "row_count": 50_000, "handoff": "h",
        "checked_at_utc": "2099-02-28T05:15:31+00:00"}),
    );
    let rig = Rig::new(&server, Some(&host))?;
    let (outcome, landed) = rig.run(now).await?;
    assert_eq!(outcome.word(), "unchanged");
    assert!(landed.is_empty());
    assert_eq!(posts(&server).await, 2);
    let state = rig.accepted()?;
    assert_eq!(state["confirmed_by"], "full");
    assert_eq!(state["full_checked_at_utc"], state["checked_at_utc"]);
    assert_eq!(state["probe"]["digest"], json!(digest(&probe)?));
    assert_eq!(state["handoff"], "h");
    // The next day's probe alone confirms it.
    let (next, _) = rig.run(now + Duration::days(1)).await?;
    assert_eq!(next.word(), "unchanged");
    assert_eq!(posts(&server).await, 3);
    assert_eq!(rig.accepted()?["confirmed_by"], "probe");
    Ok(())
}

#[tokio::test]
async fn changed_rows_are_landed_once_and_become_the_accepted_table() -> anyhow::Result<()> {
    let (probe, table) = (page(&codes(7, 2))?, table(3)?);
    let server = site(&probe, &table).await;
    let now = at("2099-03-01T05:15:00Z")?;
    let host = accepted(
        json!({"table_digest": "an-older-table", "row_count": 50_000, "handoff": "h",
        "full_checked_at_utc": "2099-02-28T05:15:31+00:00",
        "probe": {"since": "2099-01-28", "digest": "older"}}),
    );
    let rig = Rig::new(&server, Some(&host))?;
    let (outcome, landed) = rig.run(now).await?;
    assert_eq!(outcome.word(), "changed");
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].bytes, table.as_bytes());
    let state = rig.accepted()?;
    assert_eq!(state["table_digest"], json!(digest(&table)?));
    assert_eq!(state["row_count"], 50_003);
    assert!(state["table_object_key"]
        .as_str()
        .is_some_and(|key| key.starts_with("bronze/source=codegokr__legal_dong_code/")));
    assert!(state.get("handoff").is_none(), "the handoff is the host's");
    assert!(rig.config.output_dir.join("manifest.json").exists());
    Ok(())
}

#[tokio::test]
async fn a_first_run_lands_the_table_and_a_shrunk_one_is_refused() -> anyhow::Result<()> {
    let (probe, table) = (page(&[])?, table(0)?);
    let server = site(&probe, &table).await;
    let rig = Rig::new(&server, None)?;
    let (outcome, landed) = rig.run(at("2099-03-01T05:15:00Z")?).await?;
    assert_eq!((outcome.word(), landed.len()), ("changed", 1));

    // A table smaller than the accepted one by more than the contract's share stops the run and
    // leaves the state as it was.
    let held = accepted(json!({"table_digest": "t", "row_count": 60_000,
        "full_checked_at_utc": "2099-02-28T05:15:31+00:00"}));
    let shrunk = Rig::new(&server, Some(&held))?;
    let error = shrunk
        .run(at("2099-03-01T05:15:00Z")?)
        .await
        .err()
        .context("a shrunk table must fail the run")?;
    assert!(format!("{error:#}").contains("fewer than the previous 60000"));
    assert_eq!(shrunk.accepted()?, held);
    Ok(())
}
