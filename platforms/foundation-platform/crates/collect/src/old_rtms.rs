//! Temporary: the old 실거래가 collector beside the engine's.

use std::{collections::BTreeMap, time::Duration};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use collection_application::ports::BronzeIngestUnitOfWork;
use collection_domain::{source_slug, SourceAuthKind, SourceCatalogEntry, SourcePayloadFormat};
use foundation_outbox::{FileObjectStorage, ObjectStorageService};
use foundation_shared_kernel::ids::SourceCatalogId;
use outbound_http_infrastructure::ApiRates;
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;
use wiremock::{matchers::method, Mock, MockServer, Request, ResponseTemplate};

use crate::{
    bronze::Bronze,
    bronze_line_objects::{JsonLinesWriter, LineObjects, Target},
    data_go_kr::{call_gateway, read_answer, Answer, ResultCodes},
    http::Http,
    old_hub::landed,
    recording_ledger::RecordingLedger,
    seen::Seen,
    source::Task,
    sources::{self, code_go_kr::Regions},
};

const PROVIDER: &str = "data.go.kr";

#[derive(Deserialize)]
struct Kind {
    service: String,
    operation: String,
}

#[derive(Deserialize)]
struct SourceContract {
    base_url: String,
    user_agent: String,
    result_type: String,
    result_codes: ResultCodes,
    page_size: u64,
    request_timeout_seconds: u64,
    kinds: BTreeMap<String, Kind>,
}

/// One whole month of one kind: its response lines, the rows the 시군구 counted, and the calls it took.
#[derive(Debug, Default)]
struct AskedMonth {
    lines: Vec<String>,
    rows: u64,
    calls: u32,
}

/// What asking one month came to.
#[derive(Debug)]
enum MonthAnswer {
    Whole(AskedMonth),
    /// The budget, the provider's quota or an unreachable API
    /// stopped it; nothing of it is kept, and a later run asks it again.
    Stopped,
}

struct Fetcher {
    http: reqwest::Client,
    base_uri: String,
    service_key: String,
    rates: ApiRates,
}

impl Fetcher {
    fn unreachable(&self, operation: &str) -> bool {
        self.rates.unreachable(operation)
    }

    /// One call of `name`'s API.
    async fn send(
        &mut self,
        contract: &SourceContract,
        name: &str,
        params: &[(&str, String)],
        now: DateTime<Utc>,
    ) -> anyhow::Result<(String, Answer, u32)> {
        let kind = &contract.kinds[name];
        let mut query = vec![
            ("serviceKey", self.service_key.clone()),
            ("_type", contract.result_type.clone()),
        ];
        query.extend(params.iter().map(|(name, value)| (*name, value.clone())));
        let url = format!("{}/{}/{}", self.base_uri, kind.service, kind.operation);
        let rate = self.rates.rate(&kind.operation);
        let request = self.http.get(&url).query(&query);
        let call = call_gateway(rate, &kind.operation, &request).await;
        let (status, body) = call.answer?;
        let line = serde_json::to_string(&json!({
            "operation": kind.operation,
            "request": params.iter().map(|(name, value)| ((*name).to_owned(), JsonValue::from(value.clone()))).collect::<serde_json::Map<_, _>>(),
            "requested_at_utc": now.to_rfc3339(),
            "http_status": status,
            "body": body,
        }))?;
        let answer = read_answer(&contract.result_codes, status, &body)
            .with_context(|| format!("{} {params:?}", kind.operation))?;
        Ok((line, answer, call.attempts))
    }
}

/// Asks every 시군구 and page of one month of `name`.
async fn ask_month(
    fetcher: &mut Fetcher,
    contract: &SourceContract,
    name: &str,
    deal_ymd: &str,
    districts: &[String],
    now: DateTime<Utc>,
) -> anyhow::Result<MonthAnswer> {
    let operation = &contract.kinds[name].operation;
    let mut asked = AskedMonth::default();
    for lawd in districts {
        let mut seen = 0_u64;
        let mut counted = None;
        for page in 1_u64.. {
            if fetcher.unreachable(operation) {
                return Ok(MonthAnswer::Stopped);
            }
            let params = [
                ("LAWD_CD", lawd.clone()),
                ("DEAL_YMD", deal_ymd.to_owned()),
                ("pageNo", page.to_string()),
                ("numOfRows", contract.page_size.to_string()),
            ];
            let sent = fetcher.send(contract, name, &params, now).await;
            if fetcher.unreachable(operation) {
                return Ok(MonthAnswer::Stopped);
            }
            let (line, answer, attempts) = sent?;
            asked.calls += attempts;
            asked.lines.push(line);
            match answer {
                Answer::NoData => {
                    ensure!(
                        page == 1,
                        "{name} {deal_ymd} {lawd}: page {page} says no data after {seen} of {} rows",
                        counted.unwrap_or_default()
                    );
                    break;
                }
                Answer::QuotaRefused => {
                    return Ok(MonthAnswer::Stopped);
                }
                Answer::Rows { items, total } => {
                    // A row that came or went meanwhile moved another over a page's edge: read twice or not at all.
                    ensure!(
                        *counted.get_or_insert(total) == total,
                        "{name} {deal_ymd} {lawd}: the provider counted {} rows, then {total} at page {page}",
                        counted.unwrap_or_default()
                    );
                    seen += u64::try_from(items.len())?;
                    if items.is_empty() || seen >= total {
                        ensure!(
                            seen == total,
                            "{name} {deal_ymd} {lawd}: {seen} rows on the pages, the provider counted {total}"
                        );
                        asked.rows += total;
                        break;
                    }
                }
            }
        }
    }
    Ok(MonthAnswer::Whole(asked))
}

async fn persist<Uow, Storage>(
    contract: &SourceContract,
    name: &str,
    deal_ymd: &str,
    asked: &AskedMonth,
    at: DateTime<Utc>,
    live: (&Uow, &Storage),
) -> anyhow::Result<()>
where
    Uow: BronzeIngestUnitOfWork + ?Sized,
    Storage: ObjectStorageService + ?Sized,
{
    let kind = &contract.kinds[name];
    let id = format!("{}-{deal_ymd}", name.replace('_', "-"));
    let params_month = deal_ymd.to_owned();
    let mut objects = JsonLinesWriter::new(
        LineObjects {
            source: SourceCatalogEntry {
                id: SourceCatalogId::new(Uuid::new_v4()),
                slug: source_slug(PROVIDER, name)?,
                name: name.to_owned(),
                provider: PROVIDER.to_owned(),
                dataset_name: name.to_owned(),
                base_url: Some(contract.base_url.clone()),
                auth_kind: SourceAuthKind::ServiceKey,
                payload_format: SourcePayloadFormat::Json,
                license_name: None,
                license_url: None,
                terms_url: None,
                collection_frequency: Some("daily (root ADR-0348 §4 tiers)".to_owned()),
                is_active: true,
                created_at: at,
                updated_at: at,
                version: 1,
            },
            operation: &kind.operation,
            collected_at: at,
            file_id: Box::new(move |_| id.clone()),
            content_qualified: true,
            params: Box::new(move || json!({"deal_ymd": params_month})),
        },
        Target::Live {
            uow: live.0,
            storage: live.1,
        },
    )?;
    objects.push_group(&asked.lines).await?;
    let landed = objects.finish().await?;
    let [object] = landed.as_slice() else {
        bail!(
            "{name} {deal_ymd} landed as {} objects: one month is one object",
            landed.len()
        );
    };
    ensure!(object.written, "{name} {deal_ymd}");
    Ok(())
}

/// Three 시군구: one of two pages, one of a single row (which comes as an object), one of none.
fn answer(request: &Request) -> ResponseTemplate {
    let asked: BTreeMap<_, _> = request.url.query_pairs().into_owned().collect();
    let row =
        |n: u32| json!({"dealAmount": format!("{n}"), "umdNm": "가상동", "of": request.url.path()});
    let ok = |items: JsonValue, total: JsonValue| {
        json!({"response": {"header": {"resultCode": "000", "resultMsg": "OK"},
                            "body": {"items": {"item": items}, "totalCount": total}}})
    };
    let (sigungu, page) = (asked["LAWD_CD"].as_str(), asked["pageNo"].as_str());
    let known = asked["serviceKey"] == "the-key"
        && asked["_type"] == "json"
        && asked["numOfRows"] == "1000";
    let body = match (sigungu, page) {
        _ if !known => json!({}),
        ("99001", "1") => ok(json!([row(1), row(2)]), json!(3)),
        ("99001", "2") => ok(json!([row(3)]), json!(3)),
        ("99002", "1") => ok(row(4), json!("1")),
        _ => json!({"response": {"header": {"resultCode": "03", "resultMsg": "NO_DATA"}}}),
    };
    ResponseTemplate::new(200).set_body_json(body)
}

#[tokio::test]
async fn the_engine_lands_what_the_old_rtms_collector_landed() -> anyhow::Result<()> {
    let contract: SourceContract =
        serde_json::from_str(include_str!("old_rtms/old-contract.json"))?;
    let site = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(answer)
        .mount(&site)
        .await;
    let (spec, _) = sources::named("real-transaction-open-api")?;
    assert_eq!(spec.base_url, contract.base_url);
    assert!(spec.datasets.keys().eq(contract.kinds.keys()));
    let at = DateTime::parse_from_rfc3339("2099-06-04T03:04:05Z")?.to_utc();
    let regions = Regions {
        sigungu: ["99001", "99002", "99003"].map(str::to_owned).to_vec(),
    };
    for (name, dataset) in &spec.datasets {
        let (old, new) = (tempfile::tempdir()?, tempfile::tempdir()?);
        let (old_ledger, new_ledger) = (RecordingLedger::default(), RecordingLedger::default());
        let old_storage = FileObjectStorage::new(old.path())?;
        let new_storage = FileObjectStorage::new(new.path())?;

        let mut fetcher = Fetcher {
            http: reqwest::Client::builder()
                .user_agent(contract.user_agent.clone())
                .timeout(Duration::from_secs(contract.request_timeout_seconds))
                .build()?,
            base_uri: site.uri(),
            service_key: "the-key".to_owned(),
            rates: ApiRates::default(),
        };
        let MonthAnswer::Whole(asked) = ask_month(
            &mut fetcher,
            &contract,
            name,
            "209905",
            &regions.sigungu,
            at,
        )
        .await?
        else {
            bail!("{name} stopped");
        };
        assert_eq!((asked.rows, asked.calls), (4, 4), "{name}");
        persist(
            &contract,
            name,
            "209905",
            &asked,
            at,
            (&old_ledger, &old_storage),
        )
        .await?;

        let http = Http::new(&spec, &site.uri())?;
        let seen = Seen::nothing(&spec.bronze_source(dataset)?);
        let mut out = Bronze::new(&spec, dataset, seen, &new_ledger, &new_storage, at);
        sources::real_transaction::with_key(&spec, dataset, &regions, "the-key")?
            .fetch(&Task("209905".to_owned()), &http, &mut out)
            .await?;

        // The catalog row's two words of the dataset are the source's own now: its Korean name, and how often it is asked.
        let same = |rows: Vec<String>| -> anyhow::Result<Vec<String>> {
            rows.into_iter()
                .map(|row| {
                    let Ok(mut row) = serde_json::from_str::<JsonValue>(&row) else {
                        return Ok(row);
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
                })
                .collect()
        };
        let old = same(landed(&old_ledger, old.path())?)?;
        assert_eq!(old.len(), 5, "{name}");
        assert_eq!(old, same(landed(&new_ledger, new.path())?)?, "{name}");
    }
    Ok(())
}
