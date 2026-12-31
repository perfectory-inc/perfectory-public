//! The audit record, read by account, object and time, and exported.
//!
//! The order is always `seq`, the record's own: a filter by time selects rows but never reorders them, so an event imported late
//! is still found where the record put it. A page's `seq` cursor only pages the screen; an export's
//! cursor is the snapshot it was read in, so the next export from it misses no row committed late.
//! An export is itself recorded, as `audit.exported`.

use axum::{
    extract::State,
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use catalog_application::ports::{
    AuditAppend, AuditDigest, AuditEvent, AuditEventFilter, AuditExport, AuditStoreError,
};
use chrono::{DateTime, Utc};
use foundation_contracts::data_catalog::{
    AuditDigestView, AuditEventPage, AuditEventView, AuditImportSource, AuditImportStatusPage,
};
use serde::Deserialize;
use serde_json::json;
use service_shell::{request::answering, Caller, Json, Problem, Query, Staff};
use utoipa::IntoParams;
use uuid::Uuid;

use super::super::{bad_query, Answer};
use crate::state::AppState;

/// Rows one page answers by default and at most.
const PAGE_DEFAULT: u32 = 100;
const PAGE_MAX: u32 = 500;
/// Rows one export answers at most. The chain grows by fewer than 100 rows a day, so this is
/// more than a year; a wider export is refused rather than cut short.
const EXPORT_MAX: u32 = 50_000;

/// Which events to read. Every filter given must hold.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct AuditEventQuery {
    /// Who acted: the number they sign in as, the account id an event of before names, or `me`.
    actor: Option<String>,
    /// The source's id of the actor, e.g. `github:123` or `unix:1000@ai-server`.
    actor_external: Option<String>,
    /// The kind of what was changed, e.g. `job`.
    object_type: Option<String>,
    /// The start of the id of what was changed.
    object_id: Option<String>,
    /// Where the event came from, e.g. `dawneer`.
    source: Option<String>,
    /// The action, e.g. `operator_action.run_now`.
    action: Option<String>,
    /// The result, e.g. `failed`.
    result: Option<String>,
    /// The change every event of it shares.
    change_id: Option<String>,
    /// Happened at or after (RFC 3339).
    from: Option<DateTime<Utc>>,
    /// Happened before (RFC 3339).
    to: Option<DateTime<Utc>>,
    /// Only rows before this `seq`: the `next_before_seq` of the page before.
    before_seq: Option<i64>,
    /// Rows per page, 1 to 500 (default 100).
    limit: Option<u32>,
}

/// What to export, and as what.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct AuditExportQuery {
    /// `jsonl` (JSON Lines, the default) or `csv`.
    format: Option<String>,
    /// Who acted: the number they sign in as, the account id an event of before names, or `me`.
    actor: Option<String>,
    /// The source's id of the actor.
    actor_external: Option<String>,
    /// The kind of what was changed.
    object_type: Option<String>,
    /// The start of the id of what was changed.
    object_id: Option<String>,
    /// Where the event came from.
    source: Option<String>,
    /// The action.
    action: Option<String>,
    /// The result.
    result: Option<String>,
    /// The change every event of it shares.
    change_id: Option<String>,
    /// Happened at or after (RFC 3339).
    from: Option<DateTime<Utc>>,
    /// Happened before (RFC 3339).
    to: Option<DateTime<Utc>>,
    /// Only rows this snapshot did not see: the `cursor` of the export before.
    after: Option<String>,
}

fn parse_uuid(name: &str, value: &str) -> Answer<Uuid> {
    Uuid::parse_str(value).map_err(|_| bad_query(name, "UUID 가 아닙니다."))
}

fn word(name: &str, value: Option<&String>) -> Answer<Option<String>> {
    match value.map(|value| value.trim()) {
        None | Some("") => Ok(None),
        Some(value) if value.len() <= 300 && !value.chars().any(char::is_control) => {
            Ok(Some(value.to_owned()))
        }
        Some(_) => Err(bad_query(name, "한 줄로 300바이트까지입니다.")),
    }
}

impl AuditEventQuery {
    fn filter(&self, me: &str) -> Answer<AuditEventFilter> {
        let limit = self.limit.unwrap_or(PAGE_DEFAULT);
        if limit == 0 || limit > PAGE_MAX {
            return Err(bad_query("limit", "1에서 500까지입니다."));
        }
        if let (Some(from), Some(to)) = (self.from, self.to) {
            if from >= to {
                return Err(bad_query("from", "끝보다 앞이어야 합니다."));
            }
        }
        let actor = match self.actor.as_deref().map(str::trim) {
            None | Some("") => None,
            Some("me") => Some(me.to_owned()),
            Some(number) if number.len() <= 20 && number.bytes().all(|b| b.is_ascii_digit()) => {
                Some(number.to_owned())
            }
            Some(id) => Some(parse_uuid("actor", id)?.to_string()),
        };
        let change_id = word("change_id", self.change_id.as_ref())?
            .map(|id| parse_uuid("change_id", &id))
            .transpose()?;
        Ok(AuditEventFilter {
            actor,
            actor_external: word("actor_external", self.actor_external.as_ref())?,
            object_type: word("object_type", self.object_type.as_ref())?,
            object_id_prefix: word("object_id", self.object_id.as_ref())?,
            source: word("source", self.source.as_ref())?,
            action: word("action", self.action.as_ref())?,
            result: word("result", self.result.as_ref())?,
            change_id,
            occurred_from: self.from,
            occurred_to: self.to,
            before_seq: self.before_seq,
            after_snapshot: None,
            limit,
        })
    }
}

/// A `pg_snapshot` as text, `xmin:xmax:xip,...` (PostgreSQL 17 「Snapshot Information
/// Functions」): checked here so that a bad cursor is a 400, not a database error.
fn snapshot_cursor(value: Option<&String>) -> Answer<Option<String>> {
    let Some(value) = word("after", value)? else {
        return Ok(None);
    };
    let mut parts = value.splitn(3, ':');
    let number = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let well_formed = matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(xmin), Some(xmax), Some(xip))
            if number(xmin) && number(xmax) && (xip.is_empty() || xip.split(',').all(number))
    );
    if well_formed {
        Ok(Some(value))
    } else {
        Err(bad_query("after", "앞서 내보낸 것의 커서가 아닙니다."))
    }
}

fn store_unavailable(error: &AuditStoreError) -> Problem {
    Problem::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "audit_unavailable",
        "지금은 감사 기록을 읽거나 쓸 수 없습니다. 잠시 뒤 다시 해 주세요.",
    )
    .caused_by(error.to_string())
}

fn view(event: AuditEvent) -> AuditEventView {
    AuditEventView {
        seq: event.seq,
        event_id: event.event_id.to_string(),
        occurred_at: event.occurred_at,
        recorded_at: event.recorded_at,
        source: event.source,
        source_event_id: event.source_event_id,
        action: event.action,
        operation: event.operation,
        actor_kind: event.actor_kind,
        actor_staff_id: event.actor_staff_id.map(|id| id.to_string()),
        actor_subject: event.actor_subject,
        actor_external: event.actor_external,
        actor_verified: event.actor_verified,
        on_behalf_of: event.on_behalf_of,
        object_type: event.object_type,
        object_id: event.object_id,
        before: event.before,
        after: event.after,
        reason: event.reason,
        applied_via_kind: event.applied_via_kind,
        applied_via_ref: event.applied_via_ref,
        result: event.result,
        error: event.error,
        change_id: event.change_id.map(|id| id.to_string()),
        request_id: event.request_id,
        txid: event.txid,
    }
}

fn digest_view(digest: AuditDigest) -> AuditDigestView {
    AuditDigestView {
        digest_no: digest.digest_no,
        from_snapshot: digest.from_snapshot,
        to_snapshot: digest.to_snapshot,
        row_count: digest.row_count,
        rows_sha256: digest.rows_sha256,
        previous_digest_sha256: digest.previous_digest_sha256,
        digest_sha256: digest.digest_sha256,
        rekor_log_index: digest.rekor_log_index,
        made_at: digest.made_at,
    }
}

/// Reads one page of the audit chain, newest first.
#[utoipa::path(
    get,
    path = "/data-catalog/v1/audit/events",
    operation_id = "listAuditEvents",
    params(AuditEventQuery),
    responses(
        (status = 200, body = AuditEventPage),
    )
)]
pub(super) async fn audit_events(
    caller: Caller<Staff>,
    State(state): State<AppState>,
    Query(query): Query<AuditEventQuery>,
) -> Answer<Json<AuditEventPage>> {
    let filter = query.filter(&caller.staff_id)?;
    let events = state
        .audit_events
        .page(&filter)
        .await
        .map_err(|error| store_unavailable(&error))?;
    let full = u32::try_from(events.len()).is_ok_and(|count| count == filter.limit);
    let next_before_seq = events.last().filter(|_| full).map(|event| event.seq);
    Ok(Json(AuditEventPage {
        events: events.into_iter().map(view).collect(),
        next_before_seq,
    }))
}

const CSV_COLUMNS: [&str; 26] = [
    "seq",
    "event_id",
    "occurred_at",
    "recorded_at",
    "source",
    "source_event_id",
    "action",
    "operation",
    "actor_kind",
    "actor_staff_id",
    "actor_subject",
    "actor_external",
    "actor_verified",
    "on_behalf_of",
    "object_type",
    "object_id",
    "before",
    "after",
    "reason",
    "applied_via_kind",
    "applied_via_ref",
    "result",
    "error",
    "change_id",
    "request_id",
    "txid",
];

fn csv_fields(event: &AuditEventView) -> [String; 26] {
    let text = |value: &Option<String>| value.clone().unwrap_or_default();
    let json = |value: &Option<serde_json::Value>| {
        value.as_ref().map(ToString::to_string).unwrap_or_default()
    };
    [
        event.seq.to_string(),
        event.event_id.clone(),
        event.occurred_at.to_rfc3339(),
        event.recorded_at.to_rfc3339(),
        event.source.clone(),
        event.source_event_id.clone(),
        event.action.clone(),
        event.operation.clone(),
        event.actor_kind.clone(),
        text(&event.actor_staff_id),
        text(&event.actor_subject),
        text(&event.actor_external),
        event.actor_verified.to_string(),
        text(&event.on_behalf_of),
        event.object_type.clone(),
        event.object_id.clone(),
        json(&event.before),
        json(&event.after),
        text(&event.reason),
        text(&event.applied_via_kind),
        text(&event.applied_via_ref),
        event.result.clone(),
        text(&event.error),
        text(&event.change_id),
        text(&event.request_id),
        event.txid.clone(),
    ]
}

// Each row carries its `seq` and `txid`. A JSON Lines export ends with one `{"digest": ...}` line
// for each digest whose range reaches the rows' transactions (with its Rekor entry), then one
// `{"cursor": ..., "uncovered": n}` line: the snapshot the rows were read in, to pass as `after` to
// the next export, and how many rows no digest covers yet. A CSV export carries the cursor and the
// count in the `X-Audit-Cursor` and `X-Audit-Uncovered` headers. The export itself is recorded as
// `audit.exported`, with the filters it used.
/// Exports every event the filters select, oldest first, as JSON Lines or CSV.
#[utoipa::path(
    get,
    path = "/data-catalog/v1/audit/events/export",
    operation_id = "exportAuditEvents",
    params(AuditExportQuery),
    responses(
        (status = 200, description = "`application/x-ndjson` or `text/csv`, oldest first", content_type = "application/x-ndjson", body = String),
    )
)]
pub(super) async fn export_audit_events(
    caller: Caller<Staff>,
    State(state): State<AppState>,
    Query(query): Query<AuditExportQuery>,
) -> Answer<Response> {
    let csv = match query.format.as_deref().map(str::trim) {
        None | Some("" | "jsonl") => false,
        Some("csv") => true,
        Some(_) => {
            return Err(bad_query("format", "jsonl 이나 csv 입니다."));
        }
    };
    let page = AuditEventQuery {
        actor: query.actor,
        actor_external: query.actor_external,
        object_type: query.object_type,
        object_id: query.object_id,
        source: query.source,
        action: query.action,
        result: query.result,
        change_id: query.change_id,
        from: query.from,
        to: query.to,
        before_seq: None,
        limit: Some(PAGE_MAX),
    };
    let mut filter = page.filter(&caller.staff_id)?;
    filter.after_snapshot = snapshot_cursor(query.after.as_ref())?;
    let AuditExport {
        events,
        cursor,
        digests,
        uncovered,
    } = state
        .audit_events
        .export(&filter, EXPORT_MAX)
        .await
        .map_err(|error| store_unavailable(&error))?;
    if events.len() > EXPORT_MAX as usize {
        return Err(Problem::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "too_many_events",
            "한 번에 50,000건까지 내보냅니다. 고르는 조건을 좁혀 주세요.",
        ));
    }
    let events: Vec<AuditEventView> = events.into_iter().map(view).collect();

    let export_id = Uuid::new_v4();
    record_export(
        &state,
        &caller.staff_id,
        &filter,
        &events,
        csv,
        export_id,
        &cursor,
    )
    .await?;

    let trailer = ExportTrailer {
        digests: digests.into_iter().map(digest_view).collect(),
        cursor,
        uncovered,
    };
    let (content_type, extension, body) = export_body(&events, &trailer, csv)?;
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Ok(disposition) = HeaderValue::from_str(&format!(
        "attachment; filename=\"audit-{export_id}.{extension}\""
    )) {
        headers.insert(header::CONTENT_DISPOSITION, disposition);
    }
    if let Ok(cursor) = HeaderValue::from_str(&trailer.cursor) {
        headers.insert("x-audit-cursor", cursor);
    }
    headers.insert("x-audit-uncovered", HeaderValue::from(trailer.uncovered));
    Ok(response)
}

/// What follows an export's rows.
struct ExportTrailer {
    digests: Vec<AuditDigestView>,
    cursor: String,
    uncovered: i64,
}

/// Records the export in the chain as `audit.exported`, with the filters it used. An export that
/// cannot be recorded is not given.
async fn record_export(
    state: &AppState,
    who: &str,
    filter: &AuditEventFilter,
    events: &[AuditEventView],
    csv: bool,
    export_id: Uuid,
    cursor: &str,
) -> Answer<()> {
    let filters = json!({
        "format": if csv { "csv" } else { "jsonl" },
        "actor": filter.actor,
        "actor_external": filter.actor_external,
        "object_type": filter.object_type,
        "object_id": filter.object_id_prefix,
        "source": filter.source,
        "action": filter.action,
        "result": filter.result,
        "change_id": filter.change_id.map(|id| id.to_string()),
        "from": filter.occurred_from,
        "to": filter.occurred_to,
        "after": filter.after_snapshot,
        "cursor": cursor,
        "rows": events.len(),
        "from_seq": events.first().map(|event| event.seq),
        "to_seq": events.last().map(|event| event.seq),
    });
    let filters = match filters {
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .filter(|(_, value)| !value.is_null())
                .collect(),
        ),
        other => other,
    };
    // An export that cannot be recorded is not given: GCP records a Data Access read the same way.
    state
        .audit_events
        .append(&AuditAppend {
            event_id: export_id,
            occurred_at: Utc::now(),
            source: "audit".to_owned(),
            source_event_id: format!("export:{export_id}"),
            action: "audit.exported".to_owned(),
            operation: "access".to_owned(),
            actor_kind: "staff".to_owned(),
            actor_staff_id: None,
            actor_subject: Some(who.to_owned()),
            object_type: "audit".to_owned(),
            object_id: "events".to_owned(),
            before: None,
            after: Some(filters),
            reason: None,
            applied_via: Some(("api".to_owned(), export_id.to_string())),
            result: "succeeded".to_owned(),
            error: None,
            change_id: None,
            request_id: answering(),
        })
        .await
        .map_err(|error| store_unavailable(&error))?;
    Ok(())
}

/// The export body: a CSV table, or JSON Lines that end with the digests and the cursor.
fn export_body(
    events: &[AuditEventView],
    trailer: &ExportTrailer,
    csv: bool,
) -> Answer<(&'static str, &'static str, String)> {
    Ok(if csv {
        // The `csv` crate quotes a field only when it holds a comma, a quote or a line break.
        let unwritten =
            |error: &dyn std::fmt::Display| Problem::internal(format!("the CSV export: {error}"));
        let mut table = csv::Writer::from_writer(Vec::new());
        table
            .write_record(CSV_COLUMNS)
            .map_err(|error| unwritten(&error))?;
        for event in events {
            table
                .write_record(csv_fields(event))
                .map_err(|error| unwritten(&error))?;
        }
        let bytes = table.into_inner().map_err(|error| unwritten(&error))?;
        let body = String::from_utf8(bytes).map_err(|error| unwritten(&error))?;
        ("text/csv; charset=utf-8", "csv", body)
    } else {
        let mut body = String::new();
        for event in events {
            body.push_str(&serde_json::to_string(event).map_err(|error| {
                Problem::internal(format!("an audit event did not serialize: {error}"))
            })?);
            body.push('\n');
        }
        for digest in &trailer.digests {
            body.push_str(&json!({ "digest": digest }).to_string());
            body.push('\n');
        }
        body.push_str(
            &json!({ "cursor": trailer.cursor, "uncovered": trailer.uncovered }).to_string(),
        );
        body.push('\n');
        ("application/x-ndjson", "jsonl", body)
    })
}

/// Each importer's cursor and the newest digest: whether the chain is being fed and witnessed.
#[utoipa::path(
    get,
    path = "/data-catalog/v1/audit/import-status",
    operation_id = "auditImportStatus",
    responses(
        (status = 200, body = AuditImportStatusPage),
    )
)]
pub(super) async fn audit_import_status(
    State(state): State<AppState>,
) -> Answer<Json<AuditImportStatusPage>> {
    let sources = state
        .audit_events
        .import_status()
        .await
        .map_err(|error| store_unavailable(&error))?;
    let latest_digest = state
        .audit_events
        .latest_digest()
        .await
        .map_err(|error| store_unavailable(&error))?
        .map(digest_view);
    Ok(Json(AuditImportStatusPage {
        sources: sources
            .into_iter()
            .map(|source| AuditImportSource {
                source: source.source,
                cursor: source.cursor,
                state: source.state,
                advanced_at: source.advanced_at,
            })
            .collect(),
        latest_digest,
    }))
}

#[cfg(test)]
mod tests {
    use super::{export_body, ExportTrailer, CSV_COLUMNS};

    #[test]
    fn the_csv_export_quotes_a_field_only_when_it_must_be() -> anyhow::Result<()> {
        let event = serde_json::from_value(serde_json::json!({
            "seq": 7,
            "event_id": "e",
            "occurred_at": "2026-12-03T00:00:00Z",
            "recorded_at": "2026-12-03T00:00:01Z",
            "source": "plain",
            "source_event_id": "a,b",
            "action": "say \"hi\"",
            "operation": "two\nlines",
            "actor_kind": "staff",
            "actor_verified": true,
            "object_type": "t",
            "object_id": "o",
            "result": "ok",
            "txid": "9"
        }))?;
        let trailer = ExportTrailer {
            digests: Vec::new(),
            cursor: String::new(),
            uncovered: 0,
        };
        let (_, _, body) =
            export_body(&[event], &trailer, true).map_err(|error| anyhow::anyhow!("{error:?}"))?;
        assert_eq!(
            body,
            format!(
                "{}\n7,e,2026-12-03T00:00:00+00:00,2026-12-03T00:00:01+00:00,plain,\"a,b\",\"say \"\"hi\"\"\",\"two\nlines\",staff,,,,true,,t,o,,,,,,ok,,,,9\n",
                CSV_COLUMNS.join(",")
            )
        );
        Ok(())
    }
}
