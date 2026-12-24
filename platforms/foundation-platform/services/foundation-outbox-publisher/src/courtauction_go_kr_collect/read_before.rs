//! What the site answered before: what this run need not ask again, or not yet.
//!
//! Read from the lines Bronze holds (`collect::seen`), never from a table a load makes of them: while that load was
//! stopped, the collector asked the same things every day.

use std::collections::{HashMap, HashSet};

use anyhow::Context as _;
use chrono::{DateTime, Duration, Utc};
use collect::seen::Seen;
use collection_domain::source_slug;
use foundation_outbox::ObjectStorageService;
use serde_json::Value as JsonValue;
use sqlx::PgPool;

use super::{
    cases::{CaseDocuments, CaseKey},
    detail::{ItemDetail, Key, LastRead},
    dividends::DividendNotices,
    specs::{SaleSpecifications, Version},
    KST_HOURS, PROVIDER,
};

/// What a line answered: its key, and what tells its answer from another.
pub(super) type Answer = Option<(Vec<String>, String)>;

/// The ledger and the store the answers are read from.
#[derive(Clone, Copy)]
pub(crate) struct ReadBefore<'a> {
    pub(crate) ledger: &'a PgPool,
    pub(crate) storage: &'a dyn ObjectStorageService,
}

impl ReadBefore<'_> {
    async fn answered(
        &self,
        dataset: &str,
        answer: impl Fn(&JsonValue) -> Answer + Send + Sync,
    ) -> anyhow::Result<Seen> {
        Seen::load_lines(
            self.ledger,
            &source_slug(PROVIDER, dataset)?,
            self.storage,
            |line| answer(line).map(|(key, fingerprint)| (key.join("|"), fingerprint)),
        )
        .await
        .with_context(|| format!("failed to read what {dataset} answered before"))
    }

    /// The last read of each property.
    pub(crate) async fn properties(
        &self,
        detail: &ItemDetail,
    ) -> anyhow::Result<HashMap<Key, LastRead>> {
        let seen = self
            .answered(&detail.dataset_slug, |line| detail_line(detail, line))
            .await?;
        Ok(last_reads(&seen, detail.key_fields.len())
            .map(|(key, _, read)| (key, read))
            .collect())
    }

    /// The last read of each case: its newest run, any document.
    pub(crate) async fn cases(
        &self,
        documents: &CaseDocuments,
    ) -> anyhow::Result<HashMap<CaseKey, LastRead>> {
        let mut last: HashMap<CaseKey, (DateTime<Utc>, LastRead)> = HashMap::new();
        for document in &documents.documents {
            let object = &document.request_object;
            let seen = self
                .answered(&document.dataset_slug, |line| {
                    case_line(documents, object, line)
                })
                .await?;
            for (case, at, read) in last_reads(&seen, documents.key_fields.len()) {
                if last.get(&case).is_none_or(|(known, _)| *known < at) {
                    last.insert(case, (at, read));
                }
            }
        }
        Ok(last
            .into_iter()
            .map(|(case, (_, read))| (case, read))
            .collect())
    }

    /// The specification versions stored, or gone.
    pub(crate) async fn specifications(
        &self,
        specs: &SaleSpecifications,
    ) -> anyhow::Result<HashSet<Version>> {
        let seen = self.answered(&specs.dataset_slug, spec_line).await?;
        Ok(keys(&seen)
            .filter_map(|(key, ..)| <Version>::try_from(key).ok())
            .collect())
    }

    /// The cases whose 물건 list was read.
    pub(crate) async fn dividend_cases(
        &self,
        notices: &DividendNotices,
    ) -> anyhow::Result<HashSet<(String, String)>> {
        let seen = self
            .answered(&notices.dataset_slug, |line| dividend_line(notices, line))
            .await?;
        Ok(keys(&seen)
            .filter_map(|(key, ..)| <[String; 2]>::try_from(key).ok())
            .map(<(String, String)>::from)
            .collect())
    }
}

/// Every item of `seen`, its key taken apart again. An object's own row names its key in the store: one part.
fn keys(seen: &Seen) -> impl Iterator<Item = (Vec<String>, &str, DateTime<Utc>)> {
    seen.items().map(|(item, fingerprint, at)| {
        (
            item.split('|').map(str::to_owned).collect(),
            fingerprint,
            at,
        )
    })
}

/// The last read of each key of `parts` parts, on the KST day its run started.
fn last_reads(
    seen: &Seen,
    parts: usize,
) -> impl Iterator<Item = (Vec<String>, DateTime<Utc>, LastRead)> + '_ {
    keys(seen)
        .filter(move |(key, ..)| key.len() == parts)
        .map(|(key, fingerprint, at)| {
            let read = LastRead {
                day: (at + Duration::hours(KST_HOURS)).date_naive(),
                fingerprint: fingerprint.to_owned(),
            };
            (key, at, read)
        })
}

/// The key a line's request names, in the order of `fields`.
fn asked<'a>(
    line: &JsonValue,
    object: &str,
    fields: impl IntoIterator<Item = &'a String>,
) -> Option<Vec<String>> {
    let request = line["request"].get(object)?;
    fields
        .into_iter()
        .map(|field| super::detail::text(&request[field]))
        .collect()
}

fn fingerprint(line: &JsonValue) -> String {
    super::detail::text(&line["list_fingerprint"]).unwrap_or_else(|| "-".to_owned())
}

pub(super) fn detail_line(detail: &ItemDetail, line: &JsonValue) -> Answer {
    let key = asked(line, &detail.request_object, detail.key_fields.keys())?;
    Some((key, fingerprint(line)))
}

pub(super) fn case_line(documents: &CaseDocuments, object: &str, line: &JsonValue) -> Answer {
    let key = asked(line, object, &documents.key_fields)?;
    Some((key, fingerprint(line)))
}

/// A version is done once stored or gone; any other outcome is asked again.
pub(super) fn spec_line(line: &JsonValue) -> Answer {
    let outcome = line["outcome"].as_str()?;
    if !matches!(outcome, "stored" | "gone") {
        return None;
    }
    let request = &line["request"];
    let key = ["court_office_code", "case_no", "item_seq", "document_id"]
        .iter()
        .map(|field| super::detail::text(&request[field]))
        .collect::<Option<Vec<_>>>()?;
    Some((key, outcome.to_owned()))
}

/// A case is done once its 물건 list came with a property in it.
pub(super) fn dividend_line(notices: &DividendNotices, line: &JsonValue) -> Answer {
    if line["operation"].as_str() != Some(notices.objects_operation.as_str()) {
        return None;
    }
    let body: JsonValue = serde_json::from_str(line["body"].as_str()?).ok()?;
    let listed = body.pointer(&notices.objects_pointer)?.as_array()?;
    let key = asked(line, &notices.objects_request_object, &notices.case_fields)?;
    (!listed.is_empty()).then(|| (key, listed.len().to_string()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Each kind of line, as the run writes it, gives back the key the run asked it with.
    #[test]
    fn a_line_names_what_the_run_would_ask() -> anyhow::Result<()> {
        let contract = super::super::source_contract()?;
        let detail = &contract.item_detail;
        let key: Vec<String> = ["B999999", "20990130099999", "1"].map(str::to_owned).into();
        let line = json!({
            "request": super::super::detail::request_body(detail, &key),
            "list_fingerprint": "aa", "read_outcome": "failed",
        });
        assert_eq!(
            detail_line(detail, &line),
            Some((key.clone(), "aa".to_owned()))
        );
        assert_eq!(detail_line(detail, &json!({"request": {}})), None);

        let documents = &contract.case_documents;
        let case = key[..2].to_vec();
        for document in &documents.documents {
            let request = super::super::cases::request_body(documents, document, &case, None);
            let line = json!({"request": request, "list_fingerprint": "bb"});
            assert_eq!(
                case_line(documents, &document.request_object, &line),
                Some((case.clone(), "bb".to_owned()))
            );
        }

        let spec = |outcome: &str| {
            json!({"request": {"court_office_code": "B999999", "case_no": "20990130099999", "item_seq": "1",
                               "document_id": "synthetic"}, "outcome": outcome})
        };
        let version = [&key[..], &["synthetic".to_owned()]].concat();
        for done in ["stored", "gone"] {
            assert_eq!(
                spec_line(&spec(done)),
                Some((version.clone(), done.to_owned()))
            );
        }
        for open in ["failed", "captcha", "not_stored", "no_document"] {
            assert_eq!(spec_line(&spec(open)), None, "{open}");
        }

        let notices = &contract.dividend_notices;
        let objects = |operation: &str, listed: JsonValue| {
            json!({
                "operation": operation,
                "request": notices.objects_body(&json!({"cortOfcCd": "B999999", "csNo": "20990130099999"})),
                "body": json!({"data": {"dlt_dstrtDemnLstDts": listed}}).to_string(),
            })
        };
        let operation = notices.objects_operation.as_str();
        assert_eq!(
            dividend_line(notices, &objects(operation, json!([{}]))),
            Some((case, "1".to_owned()))
        );
        assert_eq!(dividend_line(notices, &objects(operation, json!([]))), None);
        assert_eq!(
            dividend_line(notices, &objects(&notices.operation, json!([{}]))),
            None
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_read_is_of_the_korean_day_its_run_started() -> anyhow::Result<()> {
        let mut seen = Seen::nothing("synthetic");
        let late = DateTime::parse_from_rfc3339("2099-01-02T16:05:00Z")?.to_utc();
        seen.note("B999999|20990130099999|1", "aa", late).await?;
        seen.note("bronze/source=synthetic/part.gz", "bb", late)
            .await?;
        let read = LastRead {
            day: "2099-01-03".parse()?,
            fingerprint: "aa".to_owned(),
        };
        let key: Vec<String> = ["B999999", "20990130099999", "1"].map(str::to_owned).into();
        assert_eq!(
            last_reads(&seen, 3).collect::<Vec<_>>(),
            [(key, late, read)]
        );
        Ok(())
    }
}
