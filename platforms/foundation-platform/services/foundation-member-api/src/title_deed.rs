//! A direct listing's title deed (등기사항증명서), uploaded by its lister and read for staff (owner 2026-12-21).
//!
//! What a deed says of its land or building: its location (the `[토지]`·`[건물]`·`[집합건물]` line every page heads
//! with), its owners (the 주요 등기사항 요약's `(소유자)`·`(공유자)` rows, or the 갑구's last 소유자 when a deed has no
//! summary) and each owner's registration number: a corporation's (법인등록번호) is whole, a person's is masked
//! past the birth date. An owner's name is never kept: only its keyed hash, which staff's card compares with the
//! business's 대표 the tax office confirmed.

use axum::extract::State;
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{Caller, Json, Path, Query, Staff};
use sqlx::PgPool;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::certificate::Line;
use crate::papers::{self, Masked, Papers};
use crate::vault::Vault;
use crate::{audit, contract, Answer, AppState};

/// A title deed's document kind.
pub const KIND: &str = "title_deed";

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
pub const CORPORATE: [&str; 9] = [
    "회사", "(주)", "㈜", "법인", "조합", "재단", "사단", "공사", "공단",
];

/// Whether `number` starts as a corporation's registration number: its registry's code (four digits, from 1101 to 2850)
/// and its kind's (two, from 11 to 86), by the rule on registration numbers (별표 2, 3).
#[must_use]
pub fn starts_as_corporations(number: &str) -> bool {
    let two = |at: usize| {
        number
            .get(at..at + 2)
            .and_then(|two| two.parse::<u32>().ok())
    };
    matches!(two(0), Some(11..=28)) && matches!(two(4), Some(11..=15 | 21 | 22 | 31..=86))
}

/// Whether `number` is 13 digits, the last a corporation's registration number's check digit (weights 1, 2, 1, 2, …).
#[must_use]
pub fn is_corporate(number: &str) -> bool {
    let digits: Vec<u32> = number.chars().filter_map(|c| c.to_digit(10)).collect();
    let [body @ .., check] = digits.as_slice() else {
        return false;
    };
    let sum: u32 = body
        .iter()
        .zip([1, 2].into_iter().cycle())
        .map(|(digit, weight)| digit * weight)
        .sum();
    digits.len() == 13 && (10 - sum % 10) % 10 == *check
}

/// A corporation's 13-digit registration number (법인등록번호): a corporation's name, and a number that starts as one's.
/// Anything else is none: a person's number is masked on a deed, and a whole one (a resident registration number) is
/// never kept.
fn whole(name: &str, front: &str, back: &str) -> Option<String> {
    let number = format!("{front}{back}");
    (!number.contains('*')
        && starts_as_corporations(&number)
        && CORPORATE.iter().any(|word| name.contains(word)))
    .then_some(number)
}

/// `text` without its spaces, as names are compared.
pub(crate) fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// What `lines` say, top to bottom.
#[must_use]
pub fn read<L: AsRef<str>>(lines: &[L]) -> DeedReading {
    // Literal patterns, which the tests below compile.
    let (Ok(location), Ok(summary_owner), Ok(ledger_owner), Ok(number)) = (
        Regex::new(r"^\s*\[\s*(토\s*지|건\s*물|집\s*합\s*건\s*물)\s*\]\s*(.+?)\s*(고유번호.*)?$"),
        Regex::new(r"^\s*(.+?)\s*\(\s*(소유자|공유자)\s*\)"),
        Regex::new(r"(소유자|공유자)\s+(\D+?)\s+(\d{6})\s*-\s*([0-9*]{7})"),
        Regex::new(r"(\d{6})\s*-\s*([0-9*]{7})"),
    ) else {
        return DeedReading::default();
    };
    let address = lines.iter().enumerate().find_map(|(at, line)| {
        let found = location.captures(line.as_ref())?;
        let place = found.get(2)?.as_str().trim();
        // As long as an address is kept: a longer one is none.
        (place.chars().count() <= 300).then(|| (place.to_owned(), at))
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
        // shortcut: without the summary only the 갑구's last 소유자 is taken, a co-owned deed's others missed; staff
        // read the photo.
        owners.extend(lines.iter().enumerate().rev().find_map(|(at, line)| {
            let found = ledger_owner.captures(line.as_ref())?;
            let name = compact(&found[2]);
            Some(Owner {
                corp_no: whole(&name, &found[3], &found[4]),
                name,
                line: at,
            })
        }));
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

/// A deed's reading as it is kept (`member.title_deed_reading`).
pub struct KeptReading {
    unread_reason: Option<&'static str>,
    address: Option<String>,
    owner_hashes: Vec<Vec<u8>>,
    corp_nos: Vec<String>,
    evidence: Value,
}

/// What the deed `paper` says, as it is kept: nothing of a paper the reader did not take.
///
/// # Errors
/// The vault cannot make a name's hash.
pub async fn reading(vault: &dyn Vault, paper: &Masked) -> anyhow::Result<KeptReading> {
    let reading = read(&paper.lines);
    let mut owner_hashes = Vec::with_capacity(reading.owners.len());
    for owner in &reading.owners {
        owner_hashes.push(name_hash(vault, &owner.name).await?);
    }
    Ok(KeptReading {
        unread_reason: paper.lines.is_empty().then_some("refused"),
        evidence: evidence(&paper.lines, &reading),
        corp_nos: reading
            .owners
            .into_iter()
            .filter_map(|owner| owner.corp_no)
            .collect(),
        address: reading.address.map(|(address, _)| address),
        owner_hashes,
    })
}

/// Keeps what the deed `document_id` says.
///
/// # Errors
/// The store refuses the write.
pub async fn record(
    tx: &mut sqlx::PgConnection,
    document_id: Uuid,
    reading: KeptReading,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.title_deed_reading (document_id, unread_reason, address, owner_hashes, corp_nos, evidence) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (document_id) DO NOTHING",
    )
    .bind(document_id)
    .bind(reading.unread_reason)
    .bind(reading.address)
    .bind(reading.owner_hashes)
    .bind(reading.corp_nos)
    .bind(reading.evidence)
    .execute(tx)
    .await?;
    Ok(())
}

/// `?business_id=` of the staff card.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OwnershipQuery {
    /// 매물을 올린 사업자(매물 심사의 `business_id`): 소유자를 그 대표·법인등록번호와 견준다.
    #[param(value_type = Uuid, required = false)]
    business_id: Option<Uuid>,
}

/// 직원이 직거래 매물의 소유 확인 서류(올린 등기부, 대리인이면 위임장·인감증명서)를 본다: 각 쪽을 5분 동안 여는 서명 링크(주민등록번호 뒤 6자리는 칠해져 있다), 등기부는 Textract 가 읽은 소재지(배치된 `place_id`)·소유자 대조(본인인증 실명·사업자 대표·법인등록번호)·근거 상자. 결정은 직원이 한다. 볼 때마다 감사한다.
#[utoipa::path(
    get,
    path = "/v1/staff/listings/{listing_id}/ownership",
    operation_id = "staffListingOwnership",
    params(OwnershipQuery),
    responses(
        (status = 200, description = "그 매물에 올린 서류들, 최신 것 먼저.", body = [contract::StaffOwnershipDocument]),
    )
)]
pub(crate) async fn staff_ownership(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(listing_id): Path<Uuid>,
    Query(query): Query<OwnershipQuery>,
) -> Answer<Json<Vec<Value>>> {
    Ok(Json(
        ownership(
            &state.pool,
            &state.papers,
            &caller.staff_id,
            listing_id,
            query.business_id,
        )
        .await?,
    ))
}

/// One uploaded document's row: its id, member, kind, object, its newest masking and the card's base.
type DocumentRow = (Uuid, Uuid, String, String, Option<i16>, Option<bool>, Value);

/// The documents uploaded for `listing_id` as `staff` see them, the newest first, each with links that open its pages for
/// five minutes; each look audited.
///
/// Those of a member who left are no one's to see while they wait for the erasure.
/// A deed with what was read in it: its location placed, its owners compared with the lister's verified name and
/// `business_id`'s 대표 and 법인등록번호 as the tax office confirmed them. Staff decide.
///
/// # Errors
/// A read or a link fails.
pub async fn ownership(
    pool: &PgPool,
    papers: &Papers,
    staff: &str,
    listing_id: Uuid,
    business_id: Option<Uuid>,
) -> anyhow::Result<Vec<Value>> {
    let documents: Vec<DocumentRow> = sqlx::query_as(&format!(
        "SELECT d.document_id, d.member_id, d.document_type, d.object_key, k.pages, k.waits_for IS NOT NULL, \
         jsonb_build_object('document_id', d.document_id, 'kind', d.document_type, 'recorded_at', d.recorded_at) \
         FROM member.listing_document l JOIN member.broker_document d USING (document_id) {} \
         JOIN member.member_current v ON v.member_id = d.member_id AND v.left_at IS NULL \
         WHERE l.listing_id = $1 ORDER BY d.recorded_at DESC, d.document_id DESC LIMIT 100",
        papers::newest("document_id", "d.document_id")
    ))
    .bind(listing_id)
    .fetch_all(pool)
    .await?;
    // The business's newest claim that kept them.
    let business: Option<(Option<Vec<u8>>, Option<String>)> = sqlx::query_as(
        // A 법인등록번호 the tax office did not confirm matches no deed's owner.
        "SELECT c.representative_hash, CASE WHEN 'corp_no' = ANY (c.unconfirmed) THEN NULL ELSE c.corp_no END \
         FROM member.business_claim c \
         JOIN member.business b USING (business_no) \
         WHERE b.business_id = $1 AND c.representative_hash IS NOT NULL \
         ORDER BY c.recorded_at DESC LIMIT 1",
    )
    .bind(business_id)
    .fetch_optional(pool)
    .await?;
    let (representative, corp_no) = business.unwrap_or_default();
    let mut shown = Vec::with_capacity(documents.len());
    for (document_id, member_id, kind, object, pages, waiting, mut card) in documents {
        papers
            .shown(member_id, &object, pages.zip(waiting), &mut card)
            .await?;
        if kind == KIND {
            // The name the agency returned, never one the member typed.
            let lister: Option<Option<Vec<u8>>> = sqlx::query_scalar(&format!(
                "SELECT {} FROM member.identity_verification v WHERE v.member_id = $1",
                crate::identity::NAME_HASH
            ))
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
    sqlx::query(
        "INSERT INTO member.listing_document_look (document_id, listing_id, staff_subject) \
         SELECT document_id::uuid, $2, $3 FROM jsonb_array_elements_text($1) AS document_id",
    )
    .bind(json!(ids))
    .bind(listing_id)
    .bind(staff)
    .execute(&mut *tx)
    .await?;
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

/// `?since=` of [`opened`]: when the version under review was written.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Since {
    since: chrono::DateTime<chrono::Utc>,
}

/// 직원이 그 매물에 올라온 등기부를 since 뒤에 열어 봤는지, 아직 가리지 않은 서류가 있는지. 매물 서비스가 심사를 결정할 때 묻는다.
#[utoipa::path(
    get,
    path = "/v1/listings/{listing_id}/ownership/opened",
    operation_id = "titleDeedOpened",
    params(Since),
    responses((status = 200, description = "title_deed 가 참이면 열어 봤다. unpainted 가 참이면 주민등록번호를 아직 다 가리지 않은 서류가 있어 결정할 수 없다.", body = Object))
)]
pub(crate) async fn opened(
    State(state): State<AppState>,
    Path(listing_id): Path<Uuid>,
    Query(Since { since }): Query<Since>,
) -> Answer {
    let opened = title_deed_opened(&state.pool, listing_id, since).await?;
    let unpainted: bool = sqlx::query_scalar(&format!(
        "SELECT EXISTS (SELECT FROM member.listing_document l JOIN member.broker_document d USING (document_id) \
         WHERE l.listing_id = $1 AND {})",
        papers::unpainted("document_id", "d.document_id")
    ))
    .bind(listing_id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(
        json!({ "title_deed": opened, "unpainted": unpainted }),
    ))
}

/// Whether staff opened a title deed uploaded for `listing_id` since `since`.
///
/// # Errors
/// The store refuses the read.
pub async fn title_deed_opened(
    pool: &PgPool,
    listing_id: Uuid,
    since: chrono::DateTime<chrono::Utc>,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM member.listing_document_look l JOIN member.broker_document d USING (document_id) \
         WHERE l.listing_id = $1 AND l.looked_at >= $2 AND d.document_type = $3)",
    )
    .bind(listing_id)
    .bind(since)
    .bind(KIND)
    .fetch_one(pool)
    .await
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
    fn a_corporations_number_is_kept_without_a_check_digit_and_a_persons_never() {
        let lines = [
            "합성 주인 (소유자) 700101-1234567",
            "주식회사합성 대표 합성 주인 (공유자) 700101-1234567",
            "주식회사합성 (공유자) 110111-1******",
            // Since the rule of 2024-11-29 its last seven digits are a serial.
            "주식회사합성 (공유자) 110111-0123456",
        ];
        let numbers: Vec<_> = read(&lines)
            .owners
            .into_iter()
            .map(|owner| owner.corp_no)
            .collect();
        assert_eq!(
            numbers,
            [None, None, None, Some("1101110123456".to_owned())]
        );
    }

    #[test]
    fn an_address_longer_than_is_kept_is_none() {
        let line = |long: usize| format!("[건물] {}", "가".repeat(long));
        assert!(read(&[line(300)]).address.is_some());
        assert_eq!(read(&[line(301)]).address, None);
    }

    #[test]
    fn a_page_without_the_location_or_an_owner_reads_none() {
        assert_eq!(read(&["을 구", "근저당권설정"]), DeedReading::default());
    }
}
