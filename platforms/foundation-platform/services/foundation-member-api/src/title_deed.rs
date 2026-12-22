//! A direct listing's title deed (등기사항증명서), uploaded by its lister and read for staff (owner 2026-12-21).
//!
//! What a deed says of its land or building: its location (the `[토지]`·`[건물]`·`[집합건물]` line every page heads
//! with), its owners (the 주요 등기사항 요약's `(소유자)`·`(공유자)` rows, or the 갑구's last 소유자 when a deed has no
//! summary) and each owner's registration number: a corporation's (법인등록번호) is whole, a person's is masked
//! past the birth date. An owner's name is never kept: only its keyed hash, which staff's card compares with the
//! business's 대표 the tax office confirmed.

use std::time::Duration;

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::certificate::{Job, Line, TextReader};
use crate::staff::{failed, staff_subject};
use crate::vault::{MemberKeys, Vault};
use crate::{audit, uuid_parameter, AppState};

/// A title deed's document kind.
pub const KIND: &str = "title_deed";
/// How long a staff member's link to a document opens it.
const VIEW_SECONDS: u64 = 300;
/// The waits between asking how a deed's reading goes after its upload (a deed of a few pages reads in seconds); one
/// still reading after them is asked again when staff open its card.
const POLLS: [u64; 6] = [3, 5, 10, 20, 40, 60];

/// What a deed says, each value with the line it was read from.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DeedReading {
    /// The location as the deed writes it, without its 고유번호.
    pub address: Option<(String, usize)>,
    /// Each current owner: its name (spaces removed), its registration number when whole (a corporation's, 13
    /// digits), and its line.
    pub owners: Vec<Owner>,
}

/// One owner a deed names.
#[derive(Debug, PartialEq, Eq)]
pub struct Owner {
    /// The name, spaces removed: hashed, never kept.
    pub name: String,
    /// A corporation's registration number (13 digits); none for a person's, which the deed masks.
    pub corp_no: Option<String>,
    /// The line it was read from.
    pub line: usize,
}

/// What a corporation's name holds; a person's never does.
const CORPORATE: [&str; 9] = [
    "회사", "(주)", "㈜", "법인", "조합", "재단", "사단", "공사", "공단",
];

/// A corporation's 13-digit registration number (법인등록번호): a corporation's name, and the number's check digit
/// (weights 1, 2, 1, 2, …). Anything else is none: a person's number is masked on a deed, and a whole one (a resident
/// registration number) is never kept.
fn whole(name: &str, front: &str, back: &str) -> Option<String> {
    let number = format!("{front}{back}");
    let digits: Vec<u32> = number.chars().filter_map(|c| c.to_digit(10)).collect();
    let [body @ .., check] = digits.as_slice() else {
        return None;
    };
    let sum: u32 = body
        .iter()
        .zip([1, 2].into_iter().cycle())
        .map(|(digit, weight)| digit * weight)
        .sum();
    (digits.len() == 13
        && (10 - sum % 10) % 10 == *check
        && CORPORATE.iter().any(|word| name.contains(word)))
    .then_some(number)
}

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The owners the 갑구's last ownership entry names: its one 소유자, or each of its 공유자, one a share, up to the next
/// entry or section.
// shortcut: a later transfer of one share names its new holder alone, so the other holders are missed; staff read the
// deed itself.
fn ledger_owners<L: AsRef<str>>(lines: &[L]) -> Vec<Owner> {
    // Literal patterns, which the tests below compile.
    let (Ok(entry), Ok(holder), Ok(next)) = (
        Regex::new(r"(소유자|공유자)(\s|$)"),
        Regex::new(
            r"(?:^|\s)(?:지분\s+(?:\d+\s*분의\s*\d+\s+)?)?([^\d\s][^\d]*?)\s+(\d{6})\s*-\s*([0-9*]{7})",
        ),
        Regex::new(
            r"^\s*(【|을\s*구|\d+(-\d+)?\s*(소유권|가압류|압류|가처분|가등기|임의경매|강제경매|공매|\d+번))|채권자|권리자",
        ),
    ) else {
        return Vec::new();
    };
    let last = lines.iter().enumerate().rev().find_map(|(at, line)| {
        let found = entry.captures(line.as_ref())?;
        Some((at, found.get(0)?.end(), &found[1] == "공유자"))
    });
    let Some((first, after, shared)) = last else {
        return Vec::new();
    };
    lines
        .iter()
        .enumerate()
        .skip(first)
        .map(|(at, line)| (at, &line.as_ref()[if at == first { after } else { 0 }..]))
        .take_while(|(at, line)| *at == first || !next.is_match(line))
        .filter_map(|(at, line)| {
            let found = holder.captures(line)?;
            let name = compact(&found[1]);
            Some(Owner {
                corp_no: whole(&name, &found[2], &found[3]),
                name,
                line: at,
            })
        })
        .take(if shared { usize::MAX } else { 1 })
        .collect()
}

/// What `lines` say, top to bottom.
#[must_use]
pub fn read<L: AsRef<str>>(lines: &[L]) -> DeedReading {
    // Literal patterns, which the tests below compile.
    let (Ok(location), Ok(summary_owner), Ok(number)) = (
        Regex::new(r"^\s*\[\s*(토\s*지|건\s*물|집\s*합\s*건\s*물)\s*\]\s*(.+?)\s*(고유번호.*)?$"),
        Regex::new(r"^\s*(.+?)\s*\(\s*(소유자|공유자)\s*\)"),
        Regex::new(r"(\d{6})\s*-\s*([0-9*]{7})"),
    ) else {
        return DeedReading::default();
    };
    let address = lines.iter().enumerate().find_map(|(at, line)| {
        let found = location.captures(line.as_ref())?;
        Some((found.get(2)?.as_str().trim().to_owned(), at))
    });
    // The summary names only the current owners, a corporation's number on its own row.
    let mut owners: Vec<Owner> = lines
        .iter()
        .enumerate()
        .filter_map(|(at, line)| {
            let found = summary_owner.captures(line.as_ref())?;
            let name = compact(&found[1]);
            let corp_no = number
                .captures(line.as_ref())
                .and_then(|number| whole(&name, &number[1], &number[2]));
            Some(Owner {
                corp_no,
                name,
                line: at,
            })
        })
        .collect();
    if owners.is_empty() {
        owners = ledger_owners(lines);
    }
    DeedReading { address, owners }
}

/// The card's fields: each with its value as kept (none of an owner's name, only whether it is the 대표's, judged
/// when staff read it), the box and confidence of its line, and its page.
#[must_use]
pub fn evidence(lines: &[Line], reading: &DeedReading) -> Value {
    let field = |name: &str, text: Option<&str>, at: usize| {
        let line = lines.get(at)?;
        Some(json!({
            "field": name,
            "text": text,
            "confidence": line.confidence,
            "page": line.page,
            "left": line.frame.left,
            "top": line.frame.top,
            "width": line.frame.width,
            "height": line.frame.height,
        }))
    };
    reading
        .address
        .iter()
        .filter_map(|(address, at)| field("address", Some(address), *at))
        .chain(
            reading
                .owners
                .iter()
                .filter_map(|owner| field("owner", owner.corp_no.as_deref(), owner.line)),
        )
        .collect()
}

/// What a name is compared as: its keyed hash, spaces removed, under the CI's key (a CI never starts `name:`).
///
/// # Errors
/// The vault cannot make it.
pub async fn name_hash(vault: &dyn Vault, name: &str) -> anyhow::Result<Vec<u8>> {
    vault.identity(&format!("name:{}", compact(name))).await
}

/// Keeps what the job `job` read of the deed `document_id` once it is done: true when it is (or was before).
///
/// # Errors
/// The reader or a write fails.
pub async fn settle(
    pool: &PgPool,
    reader: &dyn TextReader,
    vault: &dyn Vault,
    document_id: Uuid,
    job: &str,
) -> anyhow::Result<bool> {
    let (unread, address, hashes, corp_nos, evidence) = match reader.job(job).await? {
        Job::Running => return Ok(false),
        Job::Refused(why) => (Some(why), None, Vec::new(), Vec::new(), json!([])),
        Job::Read(lines) => {
            let reading = read(&lines);
            let mut hashes = Vec::with_capacity(reading.owners.len());
            for owner in &reading.owners {
                hashes.push(name_hash(vault, &owner.name).await?);
            }
            let corp_nos: Vec<String> = reading
                .owners
                .iter()
                .filter_map(|owner| owner.corp_no.clone())
                .collect();
            let evidence = evidence(&lines, &reading);
            let address = reading.address.map(|(address, _)| address);
            (None, address, hashes, corp_nos, evidence)
        }
    };
    sqlx::query(
        "INSERT INTO member.title_deed_reading (document_id, unread_reason, address, owner_hashes, corp_nos, evidence) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (document_id) DO NOTHING",
    )
    .bind(document_id)
    .bind(unread)
    .bind(address)
    .bind(hashes)
    .bind(corp_nos)
    .bind(evidence)
    .execute(pool)
    .await?;
    Ok(true)
}

/// Asks how the deed `document_id`'s reading goes until it is done or [`POLLS`] run out, apart from the upload.
pub fn follow(state: AppState, document_id: Uuid, job: String) {
    tokio::spawn(async move {
        for wait in POLLS {
            tokio::time::sleep(Duration::from_secs(wait)).await;
            let settled = settle(
                &state.pool,
                state.reader.as_ref(),
                state.vault.as_ref(),
                document_id,
                &job,
            );
            match settled.await {
                Ok(false) => {}
                Ok(true) => return,
                Err(error) => {
                    tracing::warn!(%document_id, error = format!("{error:#}"), "a title deed's reading");
                    return;
                }
            }
        }
    });
}

/// `?business_id=` of the staff card: the business the listing is posted as (the listing review's `business_id`).
#[derive(Deserialize)]
pub struct OwnershipQuery {
    business_id: Option<Uuid>,
}

/// `GET /v1/staff/listings/{listing_id}/ownership`: the documents a direct listing's lister uploaded for it
/// (`StaffOwnershipDocument`), as [`ownership`] gives them.
pub async fn staff_ownership(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(listing_id): Path<Uuid>,
    Query(query): Query<OwnershipQuery>,
) -> Response {
    let staff = match staff_subject(&state, &headers).await {
        Ok(staff) => staff,
        Err(refused) => return refused.into_response(),
    };
    let read = ownership(
        &state.pool,
        (
            state.vault.as_ref(),
            state.files.as_ref(),
            state.reader.as_ref(),
        ),
        &staff,
        listing_id,
        query.business_id,
    );
    match read.await {
        Ok(documents) => Json(documents).into_response(),
        Err(error) => failed("a listing's ownership documents", &error),
    }
}

/// One uploaded document's row: its id, member, kind, object, the Textract job and the card's base.
type DocumentRow = (Uuid, Uuid, String, String, Option<String>, Value);

/// The documents uploaded for `listing_id` as `staff` see them, the newest first, each with a link that opens it for
/// [`VIEW_SECONDS`]; each look audited.
///
/// A deed with what was read in it: its location placed, its owners compared with the lister's verified name and
/// `business_id`'s 대표 and 법인등록번호 as the tax office confirmed them. Staff decide.
///
/// # Errors
/// A read, the reader or a link fails.
pub async fn ownership(
    pool: &PgPool,
    (vault, files, reader): (&dyn Vault, &dyn MemberKeys, &dyn TextReader),
    staff: &str,
    listing_id: Uuid,
    business_id: Option<Uuid>,
) -> anyhow::Result<Vec<Value>> {
    let documents: Vec<DocumentRow> = sqlx::query_as(
        "SELECT d.document_id, d.member_id, d.document_type, d.object_key, l.textract_job, \
         jsonb_build_object('document_id', d.document_id, 'kind', d.document_type, 'media_type', d.media_type, \
                            'recorded_at', d.recorded_at) \
         FROM member.listing_document l JOIN member.broker_document d USING (document_id) \
         WHERE l.listing_id = $1 ORDER BY d.recorded_at DESC, d.document_id DESC LIMIT 20",
    )
    .bind(listing_id)
    .fetch_all(pool)
    .await?;
    // The business's newest claim that kept them.
    let business: Option<(Option<Vec<u8>>, Option<String>)> = sqlx::query_as(
        "SELECT c.representative_hash, c.corp_no FROM member.business_claim c \
         JOIN member.business b USING (business_no) \
         WHERE b.business_id = $1 AND c.representative_hash IS NOT NULL \
         ORDER BY c.recorded_at DESC LIMIT 1",
    )
    .bind(business_id)
    .fetch_optional(pool)
    .await?;
    let (representative, corp_no) = business.unwrap_or_default();
    let lasts = Duration::from_secs(VIEW_SECONDS);
    let expires_at = chrono::Utc::now() + lasts;
    let mut shown = Vec::with_capacity(documents.len());
    for (document_id, member_id, kind, object, job, mut card) in documents {
        card["url"] = json!(files.view_url(member_id, &object, lasts).await?);
        card["url_expires_at"] = json!(expires_at);
        if kind == KIND {
            if let Some(job) = &job {
                settle(pool, reader, vault, document_id, job).await?;
            }
            // The name the agency returned, never one the member typed.
            let lister: Option<Option<Vec<u8>>> = sqlx::query_scalar(
                "SELECT name_hash FROM member.identity_verification WHERE member_id = $1",
            )
            .bind(member_id)
            .fetch_optional(pool)
            .await?;
            let lister = lister.flatten();
            let compared = (
                lister.as_deref(),
                representative.as_deref(),
                corp_no.as_deref(),
            );
            card["deed"] = deed(pool, document_id, compared).await?;
        }
        shown.push(card);
    }
    let mut tx = pool.begin().await?;
    let ids: Vec<&Value> = shown.iter().map(|card| &card["document_id"]).collect();
    audit(
        &mut tx,
        "staff.document_view",
        &format!("staff:{staff}"),
        &listing_id.to_string(),
        &json!({ "listing_id": listing_id, "document_ids": ids }),
    )
    .await?;
    tx.commit().await?;
    Ok(shown)
}

/// What a deed's reading row holds, its place beside it.
type ReadingRow = (
    Option<String>,
    Option<String>,
    Vec<Vec<u8>>,
    Vec<String>,
    Value,
    Option<String>,
    Option<String>,
);

/// What was read in the deed `document_id` (`StaffTitleDeed`), each owner compared with the lister's name hash, the
/// 대표's and the 법인등록번호; `reading` while Textract reads.
async fn deed(
    pool: &PgPool,
    document_id: Uuid,
    (lister, representative, corp_no): (Option<&[u8]>, Option<&[u8]>, Option<&str>),
) -> anyhow::Result<Value> {
    let reading: Option<ReadingRow> = sqlx::query_as(
        "SELECT r.unread_reason, r.address, r.owner_hashes, r.corp_nos, r.evidence, p.place_id, \
         p.place_unresolved_reason \
         FROM member.title_deed_reading r LEFT JOIN member.title_deed_place p USING (document_id) \
         WHERE r.document_id = $1",
    )
    .bind(document_id)
    .fetch_optional(pool)
    .await?;
    let Some((unread, address, hashes, corp_nos, evidence, place_id, unplaced)) = reading else {
        return Ok(json!({ "state": "reading" }));
    };
    if let Some(why) = unread {
        return Ok(json!({ "state": "unread", "unread_reason": why }));
    }
    let owners: Vec<Value> = hashes
        .iter()
        .map(|hash| {
            json!({
                "is_lister": lister.map(|lister| lister == hash.as_slice()),
                "is_representative": representative.map(|representative| representative == hash.as_slice()),
            })
        })
        .collect();
    Ok(json!({
        "state": "read",
        "address": address,
        "place_id": place_id,
        "place_unresolved_reason": unplaced,
        "owners": owners,
        "corp_nos": corp_nos,
        "is_company": corp_no.map(|corp_no| corp_nos.iter().any(|read| read == corp_no)),
        "evidence": evidence,
    }))
}

/// The route's `OpenAPI` path.
#[must_use]
pub fn openapi_paths() -> serde_json::Map<String, Value> {
    let Value::Object(paths) = json!({
        "/v1/staff/listings/{listing_id}/ownership": {
            "get": {
                "operationId": "staffListingOwnership",
                "summary": "직원이 직거래 매물의 소유 확인 서류(올린 등기부, 대리인이면 위임장·인감증명서)를 본다: 각 사진을 5분 동안 여는 서명 링크, 등기부는 Textract 가 읽은 소재지(배치된 place_id)·소유자 대조(본인인증 실명·사업자 대표·법인등록번호)·근거 상자. 결정은 직원이 한다. 볼 때마다 감사한다.",
                "security": [{ "staffToken": [] }],
                "parameters": [
                    uuid_parameter("listing_id"),
                    { "name": "business_id", "in": "query", "required": false, "schema": { "type": "string", "format": "uuid" },
                      "description": "매물을 올린 사업자(매물 검토 읽기의 business_id): 대표·법인등록번호와 대조한다." }
                ],
                "responses": {
                    "200": crate::inbox::list("그 매물에 올린 서류들, 최신 것 먼저.", "StaffOwnershipDocument"),
                    "401": { "description": "직원 토큰이 없거나 검증되지 않았다." },
                    "403": { "description": "직원 토큰에 사무소 확인 역할(x-member.office_staff)이 없다." },
                    "503": { "description": "직원 토큰 검증이 설정되지 않았거나 서명 키를 읽지 못했다." }
                }
            }
        }
    }) else {
        unreachable!("an object literal")
    };
    paths
}

#[cfg(test)]
mod tests {
    use super::{read, DeedReading, Owner};

    #[test]
    fn a_deed_gives_its_location_and_its_current_owners_from_the_summary() {
        let lines = [
            "등기사항전부증명서(말소사항 포함) - 토지",
            "[토지] 예시도 예시시 예시읍 예시리 123-4 고유번호 1234-2010-001234",
            "【 갑 구 】 ( 소유권에 관한 사항 )",
            "1 소유권이전 2010년3월2일 제1234호 2010년2월1일 매매 소유자 합성 옛주인 600101-******* 예시도",
            "주요 등기사항 요약 (참고용)",
            "1. 소유지분현황 ( 갑구 )",
            "합성 주인 (공유자)",
            "700101-*******",
            "주식회사합성 (공유자) 110111-1234569 2분의 1",
        ];
        assert_eq!(
            read(&lines),
            DeedReading {
                address: Some(("예시도 예시시 예시읍 예시리 123-4".to_owned(), 1)),
                owners: vec![
                    Owner {
                        name: "합성주인".to_owned(),
                        corp_no: None,
                        line: 6
                    },
                    Owner {
                        name: "주식회사합성".to_owned(),
                        corp_no: Some("1101111234569".to_owned()),
                        line: 8
                    },
                ],
            }
        );
    }

    #[test]
    fn without_a_summary_the_last_owner_of_the_ledger_is_taken() {
        let lines = [
            "[집합건물] 예시도 예시시 예시로 9 제1동 제3층 제301호",
            "1 소유권보존 소유자 합성 옛주인 600101-******* 예시도",
            "2 소유권이전 소유자 주식회사 합성 110111-7654323 예시도",
        ];
        let reading = read(&lines);
        assert_eq!(
            reading.address,
            Some(("예시도 예시시 예시로 9 제1동 제3층 제301호".to_owned(), 0))
        );
        assert_eq!(
            reading.owners,
            [Owner {
                name: "주식회사합성".to_owned(),
                corp_no: Some("1101117654323".to_owned()),
                line: 2
            }]
        );
    }

    #[test]
    fn without_a_summary_each_holder_of_the_last_entry_is_taken_and_no_creditor() {
        let lines = [
            "1 소유권보존 소유자 합성 옛주인 600101-******* 예시도",
            "2 소유권이전 2020년3월2일 제1234호 2020년2월1일 매매 공유자",
            "지분 2분의 1",
            "합성 주인 700101-*******",
            "[토지] 예시도 예시시 예시읍 예시리 123-4 고유번호 1234-2010-001234",
            "지분 2분의 1 주식회사 합성 110111-1234569",
            "3 가압류 2021년1월2일 제5호 채권자 합성은행 110111-7654323",
            "【 을 구 】 ( 소유권 이외의 권리에 관한 사항 )",
            "1 근저당권설정 채무자 합성 남 710101-*******",
        ];
        assert_eq!(
            read(&lines).owners,
            [
                Owner {
                    name: "합성주인".to_owned(),
                    corp_no: None,
                    line: 3
                },
                Owner {
                    name: "주식회사합성".to_owned(),
                    corp_no: Some("1101111234569".to_owned()),
                    line: 5
                },
            ]
        );
    }

    #[test]
    fn a_persons_whole_number_or_a_wrong_check_digit_is_never_kept() {
        let lines = [
            "합성 주인 (소유자) 700101-1234567",
            "주식회사합성 (공유자) 110111-1234560",
        ];
        assert!(read(&lines)
            .owners
            .iter()
            .all(|owner| owner.corp_no.is_none()));
    }

    #[test]
    fn a_page_without_the_location_or_an_owner_reads_none() {
        assert_eq!(read(&["을 구", "근저당권설정"]), DeedReading::default());
    }
}
