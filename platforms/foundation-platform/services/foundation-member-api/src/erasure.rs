//! A member's leaving and the erasure of what they left (config/privacy-retention.contract.json).
//!
//! `DELETE /v1/members/me` writes the request to the erasure ledger first (outside every database backup, written once
//! and never changed), then appends the leaving: from then on every read takes the member for gone. The daily erasure
//! run reads the ledger, the record of who left, and runs `erase <member_id…>` as `foundation_member_erase` once the
//! contract's `after_leave_days` have passed since the request: it takes every id as left (appending the leaving a
//! restored database took back), deletes the member's contacts, interests, notifications and memberships, and prints one
//! JSON line a member. A second run deletes nothing more. A member still inside those days is given as `--waiting`: the
//! leaving is held to and only the papers of `--at-once` go. One who asked not to wait is given as `--now` too, and who
//! ordered it is an audit event before anything is deleted.

use std::collections::BTreeSet;

use anyhow::{bail, Context};
use async_trait::async_trait;
use axum::{extract::State, http::StatusCode};
use foundation_shared_kernel::settings::non_blank;
use serde_json::{json, Value};
use service_shell::{Caller, Member, Problem};
use sqlx::{postgres::PgPoolOptions, PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    audit,
    papers::{Area, PaperStore, S3Papers},
    vault::{MemberKeys, S3MemberKeys},
    Answer, AppState,
};

/// Where a member's leaving is recorded before the store forgets them.
#[async_trait]
pub trait ErasureLedger: Send + Sync {
    /// Records that `member_id` asked to leave; a request already recorded is a success.
    async fn request(&self, member_id: Uuid) -> anyhow::Result<()>;
}

/// The ledger in S3: `<prefix><member_id>.json`, written only if absent (the task may write nothing else).
pub struct S3Ledger {
    client: aws_sdk_s3::Client,
    bucket: String,
    prefix: String,
}

impl S3Ledger {
    /// The ledger at `url` (`s3://<bucket>/<prefix>/`), with the task's credentials.
    ///
    /// # Errors
    /// `url` is not an S3 prefix.
    pub async fn new(url: &str) -> anyhow::Result<Self> {
        let (client, bucket, prefix) = s3_at(url, "the erasure ledger").await?;
        Ok(Self {
            client,
            bucket,
            prefix,
        })
    }
}

#[async_trait]
impl ErasureLedger for S3Ledger {
    async fn request(&self, member_id: Uuid) -> anyhow::Result<()> {
        let body = json!({
            "member_id": member_id,
            "requested_at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        });
        let sent = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(format!("{}{member_id}.json", self.prefix))
            .content_type("application/json")
            .body(serde_json::to_vec(&body)?.into())
            .if_none_match("*")
            .send()
            .await;
        match sent {
            Ok(_) => Ok(()),
            // 412: the request is recorded already, the first time is the one kept.
            Err(error) if error.raw_response().map(|r| r.status().as_u16()) == Some(412) => Ok(()),
            Err(error) => Err(anyhow::Error::new(error).context("the erasure ledger")),
        }
    }
}

/// The member API's one S3 client (AWS S3, not R2: the erasure ledger and the members' keys), the task's
/// credentials, with the bucket and prefix of `url`.
///
/// # Errors
/// `url` is not an S3 prefix.
pub(crate) async fn s3_at(
    url: &str,
    what: &str,
) -> anyhow::Result<(aws_sdk_s3::Client, String, String)> {
    let (bucket, prefix) = s3_prefix(url, what)?;
    let config = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
    Ok((aws_sdk_s3::Client::new(&config), bucket, prefix))
}

/// (bucket, prefix) of `s3://<bucket>/<prefix>/`, `what` named when it is not one.
pub(crate) fn s3_prefix(url: &str, what: &str) -> anyhow::Result<(String, String)> {
    let Some((bucket, prefix)) = url
        .strip_prefix("s3://")
        .and_then(|rest| rest.split_once('/'))
    else {
        bail!("{what} {url} is not s3://<bucket>/<prefix>/");
    };
    if bucket.is_empty() || prefix.is_empty() || !prefix.ends_with('/') {
        bail!("{what} {url} is not s3://<bucket>/<prefix>/");
    }
    Ok((bucket.to_owned(), prefix.to_owned()))
}

/// Appends `member_id`'s leaving unless the newest version left already: a copy of it with `left_at`.
/// The version it appended, if it appended one.
pub(crate) async fn append_leaving(
    tx: &mut PgConnection,
    member_id: Uuid,
) -> sqlx::Result<Option<i32>> {
    let newest: Option<(i32, bool)> = sqlx::query_as(
        "SELECT version, left_at IS NOT NULL FROM member.member_version WHERE member_id = $1 \
         ORDER BY version DESC LIMIT 1",
    )
    .bind(member_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((version, false)) = newest else {
        return Ok(None);
    };
    sqlx::query(
        "INSERT INTO member.member_version (member_id, version, kind, contact_id, left_at) \
         SELECT member_id, version + 1, kind, contact_id, now() FROM member.member_version \
         WHERE member_id = $1 AND version = $2",
    )
    .bind(member_id)
    .bind(version)
    .execute(&mut *tx)
    .await?;
    Ok(Some(version + 1))
}

/// 탈퇴: 삭제 원장에 요청을 남기고 탈퇴 판을 쌓는다. 이때부터 회원은 없는 사람이다. 연락처·관심·알림·사무소 소속은 정해 둔 기간(privacy-retention 계약의 `after_leave_days`) 동안 누구에게도 보이지 않게 두었다가 매일 도는 삭제 run 이 지운다.
#[utoipa::path(
    delete,
    path = "/v1/members/me",
    operation_id = "leave",
    responses(
        (status = 202, description = "탈퇴를 받았다. 지우기는 정해 둔 기간이 지난 뒤의 삭제 run 에서 끝난다."),
    )
)]
pub(crate) async fn leave(
    State(state): State<AppState>,
    caller: Caller<Member>,
) -> Answer<StatusCode> {
    // The ledger first: a leaving the store alone knew would come back with a restored database.
    state
        .ledger
        .request(caller.member_id)
        .await
        .map_err(Problem::unavailable)?;
    left(&state.pool, caller.member_id).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Appends `member_id`'s leaving with its audit event of source `member` (`member.withdraw`; the erasure run's restoring
/// of a leaving is `member.leave` of source `erasure`).
///
/// # Errors
/// The store refuses the read or the write.
pub async fn left(pool: &PgPool, member_id: Uuid) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    if let Some(version) = append_leaving(&mut tx, member_id).await? {
        audit(
            &mut tx,
            "member.withdraw",
            &format!("member:{member_id}"),
            &member_id.to_string(),
            &json!({ "version": version }),
        )
        .await?;
    }
    tx.commit().await
}

/// `erase`'s settings.
#[derive(Debug, clap::Args)]
pub struct EraseSettings {
    /// The `foundation` database as the erasure role (`foundation_member_erase`).
    #[arg(long = "database-url", env = foundation_shared_kernel::settings::names::MEMBER_API_DATABASE_URL, value_parser = non_blank)]
    pub database_url: String,
    /// Each member's data key (`s3://<bucket>/<prefix>/`): the erasure deletes theirs.
    #[arg(long = "contact-keys", env = foundation_shared_kernel::settings::names::MEMBER_API_CONTACT_KEYS, value_parser = non_blank)]
    pub contact_keys: String,
    /// The members' papers (`s3://<bucket>/<prefix>/`): the erasure deletes theirs.
    #[arg(long = "papers", env = foundation_shared_kernel::settings::names::MEMBER_API_PAPERS, value_parser = non_blank)]
    pub papers: String,
    /// `<kind>=<days>` for each kind of `config/privacy-retention.contract.json` this store keeps after a leaving
    /// (`on_leave: keep`), which the erasure run passes: each must be one of [`EXPIRIES`], and every one of them given.
    #[arg(long = "keep", value_parser = kept)]
    pub keep: Vec<(String, u16)>,
    /// A member who left and whose days before the erasure are not over: their leaving is appended again if a restore
    /// took it back, and nothing of theirs is deleted but the papers of `at_once`.
    #[arg(long = "waiting")]
    pub waiting: Vec<Uuid>,
    /// A `document_type` that waits for no days once its member left (the contract's `at_once`).
    #[arg(long = "at-once", value_parser = non_blank)]
    pub at_once: Vec<String>,
    /// One of `members` whose days are not over, erased because they asked for it.
    #[arg(long = "now", requires_all = ["ordered_by", "reason"])]
    pub now: Vec<Uuid>,
    /// The person who started that run (`github:<id>`), for the audit event.
    #[arg(long = "ordered-by", value_parser = non_blank)]
    pub ordered_by: Option<String>,
    /// Why they started it, for the audit event.
    #[arg(long = "reason", value_parser = non_blank)]
    pub reason: Option<String>,
    /// The members who left and whose days are over, by the erasure ledger; none on a day with no leaving, when the run only ends the kept
    /// kinds past their period.
    pub members: Vec<Uuid>,
}

/// The kinds this store ends by their days, by their retention contract name, and what ends each.
///
/// Each ends once its days (`$1`) are past: the rejoin checks by when the member left, a leaving member's consents once
/// their leaving is that old (the newest leaving: a restore's re-appended one never moves it later), and the papers
/// ([`PAPERS`]: what this statement names, each with its file) of listings and business claims once every listing they
/// are on has been closed that long and every claim naming them was decided by staff that long ago (the claim and its
/// decision stay, naming the paper by id).
pub const EXPIRIES: [(&str, &str); 3] = [
    (
        "rejoin_check",
        "DELETE FROM member.left_identity WHERE left_at < now() - make_interval(days => $1)",
    ),
    (
        "consent_record",
        "DELETE FROM member.consent WHERE member_id IN (SELECT member_id FROM member.member_version \
         GROUP BY member_id HAVING max(left_at) < now() - make_interval(days => $1))",
    ),
    (
        "ownership_document",
        "SELECT d.document_id, d.member_id, d.object_key FROM member.broker_document d \
         WHERE (EXISTS (SELECT 1 FROM member.listing_document l WHERE l.document_id = d.document_id) \
             OR EXISTS (SELECT 1 FROM member.business_claim c \
                 WHERE d.document_id IN (c.power_of_attorney, c.seal_certificate))) \
         AND NOT EXISTS (SELECT 1 FROM member.listing_document l WHERE l.document_id = d.document_id \
             AND NOT coalesce((SELECT e.status = 'closed' AND e.occurred_at < now() - make_interval(days => $1) \
                 FROM member.listing_event e WHERE e.listing_id = l.listing_id::text \
                 ORDER BY e.version DESC, e.occurred_at DESC LIMIT 1), false)) \
         AND NOT EXISTS (SELECT 1 FROM member.business_claim c \
             WHERE d.document_id IN (c.power_of_attorney, c.seal_certificate) \
             AND NOT EXISTS (SELECT 1 FROM member.business_claim_review r \
                 WHERE r.claim_id = c.claim_id AND r.reviewed_at < now() - make_interval(days => $1)))",
    ),
];

/// A closed listing's or a decided claim's papers (a title deed, an agent's power of attorney and seal certificate).
const PAPERS: &str = EXPIRIES[2].0;

/// What a paper's rows are deleted by, after its file: a deed's place and reading and its listings go before it.
const PAPER_ROWS: [&str; 4] = [
    "DELETE FROM member.title_deed_place WHERE document_id = $1",
    "DELETE FROM member.title_deed_reading WHERE document_id = $1",
    "DELETE FROM member.listing_document WHERE document_id = $1",
    "DELETE FROM member.broker_document WHERE document_id = $1",
];

/// The photos of uploads whose document is not there: not written after its photo was kept, or ended since. A day old,
/// so none is an upload still going, and the day's limit has counted it.
const LEFT_BEHIND: &str =
    "SELECT a.member_id, a.object_key FROM member.business_certificate_attempt a \
     WHERE a.object_key IS NOT NULL AND a.attempted_at < now() - interval '1 day' \
     AND NOT EXISTS (SELECT 1 FROM member.broker_document d WHERE d.object_key = a.object_key)";

/// The papers staff were to paint that nobody needs painted now, named as [`PAPERS`]' are: uploaded over `$1` days ago for
/// a listing that closed or a claim staff decided, or for neither. What an old member held there is for staff to paint.
const NEEDED_NO_MORE: &str = "SELECT d.document_id, d.member_id, d.object_key FROM member.broker_document d \
     WHERE (SELECT k.waits_for FROM member.paper_masking k WHERE k.document_id = d.document_id \
            ORDER BY k.masked_at DESC, k.masking_id DESC LIMIT 1) IS NOT NULL \
     AND d.document_type IN ('power_of_attorney', 'seal_certificate', 'title_deed') \
     AND d.recorded_at < now() - make_interval(days => $1) \
     AND NOT EXISTS (SELECT 1 FROM member.listing_document l WHERE l.document_id = d.document_id \
         AND NOT coalesce((SELECT e.status = 'closed' FROM member.listing_event e \
             WHERE e.listing_id = l.listing_id::text ORDER BY e.version DESC, e.occurred_at DESC LIMIT 1), false)) \
     AND NOT EXISTS (SELECT 1 FROM member.business_claim c \
         WHERE d.document_id IN (c.power_of_attorney, c.seal_certificate) \
         AND NOT EXISTS (SELECT 1 FROM member.business_claim_review r WHERE r.claim_id = c.claim_id))";

/// The members who left with a paper staff were to paint.
const LEFT_WAITING: &str = "SELECT DISTINCT p.member_id FROM \
     (SELECT document_id AS paper_id, member_id FROM member.broker_document \
      UNION ALL SELECT certificate_id, member_id FROM member.business_certificate) p \
     WHERE (SELECT k.waits_for FROM member.paper_masking k WHERE coalesce(k.document_id, k.certificate_id) = p.paper_id \
            ORDER BY k.masked_at DESC, k.masking_id DESC LIMIT 1) IS NOT NULL \
     AND (SELECT v.left_at FROM member.member_version v WHERE v.member_id = p.member_id \
          ORDER BY v.version DESC LIMIT 1) IS NOT NULL";

/// Deletes `object_key` of `member_id`, or with none all their papers, wherever they are.
async fn end_paper(
    papers: &dyn PaperStore,
    member_id: Uuid,
    object_key: Option<&str>,
) -> anyhow::Result<()> {
    for area in Area::ALL {
        papers.delete(area, member_id, object_key).await?;
    }
    Ok(())
}

/// Deletes the pages staff were to paint of members who left, whose rows go with their erasure.
async fn end_left_waiting(pool: &PgPool, papers: &dyn PaperStore) -> anyhow::Result<()> {
    let members: Vec<Uuid> = sqlx::query_scalar(LEFT_WAITING).fetch_all(pool).await?;
    for member_id in members {
        papers.delete(Area::Waiting, member_id, None).await?;
    }
    Ok(())
}

/// Deletes each photo [`LEFT_BEHIND`] names, then the attempt that named it.
async fn end_left_behind(pool: &PgPool, papers: &dyn PaperStore) -> anyhow::Result<()> {
    let photos: Vec<(Uuid, String)> = sqlx::query_as(LEFT_BEHIND).fetch_all(pool).await?;
    for (member_id, object_key) in photos {
        end_paper(papers, member_id, Some(&object_key)).await?;
        sqlx::query("DELETE FROM member.business_certificate_attempt WHERE object_key = $1")
            .bind(&object_key)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Deletes each of the papers `past` (its id, its member, its file) from `papers`: the file, then its rows. How many it ended.
async fn end_papers(
    pool: &PgPool,
    papers: &dyn PaperStore,
    past: Vec<(Uuid, Uuid, String)>,
) -> anyhow::Result<u64> {
    let mut ended = 0;
    for (document_id, member_id, object_key) in past {
        // The file first: a run failing after it leaves the rows, which the next run names and ends again.
        end_paper(papers, member_id, Some(&object_key)).await?;
        let mut tx = pool.begin().await?;
        for statement in PAPER_ROWS {
            sqlx::query(statement)
                .bind(document_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        ended += 1;
    }
    Ok(ended)
}

/// `<kind>=<days>`.
fn kept(raw: &str) -> Result<(String, u16), String> {
    let (kind, days) = raw
        .split_once('=')
        .ok_or_else(|| format!("{raw:?} is not <kind>=<days>"))?;
    let days = days
        .parse()
        .map_err(|_| format!("{raw:?}: the days are not a number"))?;
    Ok((kind.to_owned(), days))
}

/// Each of [`EXPIRIES`] with its days from `keep`, refused unless `keep` names each of them once and nothing else.
fn expiries(keep: &[(String, u16)]) -> anyhow::Result<Vec<(&'static str, &'static str, u16)>> {
    let given: BTreeSet<&str> = keep.iter().map(|(kind, _)| kind.as_str()).collect();
    let known: BTreeSet<&str> = EXPIRIES.iter().map(|(kind, _)| *kind).collect();
    if given != known || given.len() != keep.len() {
        bail!("--keep names {given:?}; this store ends exactly {known:?}, once each");
    }
    Ok(EXPIRIES
        .iter()
        .filter_map(|(kind, statement)| {
            keep.iter()
                .find(|(given, _)| given == kind)
                .map(|(_, days)| (*kind, *statement, *days))
        })
        .collect())
}

/// What a leaving member's rows are deleted by, each table's in turn.
/// A notification's reads go before it; a notification the member caused goes with theirs.
const ERASED: [(&str, &str); 22] = [
        ("notification_read", "DELETE FROM member.notification_read WHERE notification_id IN \
          (SELECT notification_id FROM member.notification WHERE member_id = $1 OR actor_member_id = $1)"),
        ("notification", "DELETE FROM member.notification WHERE member_id = $1 OR actor_member_id = $1"),
        ("interest_version", "DELETE FROM member.interest_version WHERE member_id = $1"),
        ("listing_event", "DELETE FROM member.listing_event WHERE owner_member_id = $1"),
        ("listing_report_event", "DELETE FROM member.listing_report_event \
          WHERE reporter_member_id = $1 OR owner_member_id = $1"),
        ("brokerage_membership_version", "DELETE FROM member.brokerage_membership_version WHERE member_id = $1"),
        ("business_membership_version", "DELETE FROM member.business_membership_version WHERE member_id = $1"),
        ("brokerage_claim_failure", "DELETE FROM member.brokerage_claim_failure WHERE member_id = $1"),
        // A claim's place, decision and staff's review go before it.
        ("business_claim_place", "DELETE FROM member.business_claim_place WHERE claim_id IN \
          (SELECT claim_id FROM member.business_claim WHERE member_id = $1)"),
        ("business_claim_decision", "DELETE FROM member.business_claim_decision WHERE claim_id IN \
          (SELECT claim_id FROM member.business_claim WHERE member_id = $1)"),
        ("business_claim_review", "DELETE FROM member.business_claim_review WHERE claim_id IN \
          (SELECT claim_id FROM member.business_claim WHERE member_id = $1)"),
        ("business_claim", "DELETE FROM member.business_claim WHERE member_id = $1"),
        ("business_certificate", "DELETE FROM member.business_certificate WHERE member_id = $1"),
        ("business_certificate_attempt", "DELETE FROM member.business_certificate_attempt WHERE member_id = $1"),
        // A deed's place and reading, and a document's listing, go before the document.
        ("title_deed_place", "DELETE FROM member.title_deed_place WHERE document_id IN \
          (SELECT document_id FROM member.broker_document WHERE member_id = $1)"),
        ("title_deed_reading", "DELETE FROM member.title_deed_reading WHERE document_id IN \
          (SELECT document_id FROM member.broker_document WHERE member_id = $1)"),
        ("listing_document", "DELETE FROM member.listing_document WHERE document_id IN \
          (SELECT document_id FROM member.broker_document WHERE member_id = $1)"),
        ("broker_document", "DELETE FROM member.broker_document WHERE member_id = $1"),
        ("member_suspension", "DELETE FROM member.member_suspension WHERE member_id = $1"),
        ("identity_verification", "DELETE FROM member.identity_verification WHERE member_id = $1"),
        // The account they were made for stays, the mark the import finds them by; the others merged into it go.
        ("gongzzang_import", "DELETE FROM member.gongzzang_import WHERE member_id = $1 AND merged"),
        ("contact_version", "DELETE FROM member.contact_version WHERE member_id = $1 OR contact_id IN \
          (SELECT contact_id FROM member.member_version WHERE member_id = $1 AND contact_id IS NOT NULL)"),
];

/// Appends `member_id`'s leaving a restore took back, with its audit event of source `erasure`. Whether it appended one.
async fn restore_leaving(tx: &mut PgConnection, member_id: Uuid) -> sqlx::Result<bool> {
    let Some(version) = append_leaving(tx, member_id).await? else {
        return Ok(false);
    };
    let event_id = Uuid::now_v7();
    sqlx::query(
        "SELECT member.audit($1, now(), 'erasure', $2, 'member.leave', 'modify', 'system', NULL, 'erase', \
         NULL, false, NULL, 'member', $3, NULL, $4, NULL, NULL, NULL, 'succeeded', NULL, NULL)",
    )
    .bind(event_id)
    .bind(event_id.to_string())
    .bind(member_id.to_string())
    .bind(json!({ "version": version, "left_at_restored": true }))
    .execute(&mut *tx)
    .await?;
    Ok(true)
}

/// Holds each of `waiting` as left and deletes nothing of theirs but the papers of a type in `at_once`.
///
/// One line a member, `waiting` with `left_at_restored` when a restore had taken the leaving back and how many
/// `papers` went, or `skipped` as [`erase`]'s.
///
/// # Errors
/// The store refuses a read or a write, or a paper's file is not deleted.
pub async fn hold_left(
    pool: &PgPool,
    papers: &dyn PaperStore,
    waiting: &[Uuid],
    at_once: &[String],
) -> anyhow::Result<Vec<Value>> {
    let canary = crate::canary::id(pool).await?;
    let mut lines = Vec::new();
    for &member_id in waiting {
        if member_id == canary {
            lines.push(json!({ "member_id": member_id, "skipped": "canary" }));
            continue;
        }
        let mut tx = pool.begin().await?;
        let known: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT FROM member.member WHERE member_id = $1)")
                .bind(member_id)
                .fetch_one(&mut *tx)
                .await?;
        if !known {
            lines.push(json!({ "member_id": member_id, "skipped": "unknown" }));
            continue;
        }
        let restored = restore_leaving(&mut tx, member_id).await?;
        tx.commit().await?;
        let past = sqlx::query_as(
            "SELECT document_id, member_id, object_key FROM member.broker_document \
             WHERE member_id = $1 AND document_type = ANY($2)",
        )
        .bind(member_id)
        .bind(at_once)
        .fetch_all(pool)
        .await?;
        let ended = end_papers(pool, papers, past).await?;
        lines.push(
            json!({ "member_id": member_id, "waiting": true, "left_at_restored": restored,
            "papers": ended }),
        );
    }
    Ok(lines)
}

/// Records that `by` ordered each of `members` the store knows erased before their days were over, and `reason`: an
/// audit event of source `erasure` each, before [`erase`] deletes anything.
///
/// # Errors
/// The store refuses the write.
pub async fn ordered(
    pool: &PgPool,
    members: &[Uuid],
    by: &str,
    reason: &str,
) -> anyhow::Result<()> {
    for member_id in members {
        let event_id = Uuid::now_v7();
        sqlx::query(
            "SELECT member.audit($1, now(), 'erasure', $2, 'member.erase', 'remove', 'unlinked', NULL, NULL, \
             $3, false, NULL, 'member', m.member_id::text, NULL, NULL, $4, NULL, NULL, 'requested', NULL, NULL) \
             FROM member.member m WHERE m.member_id = $5",
        )
        .bind(event_id)
        .bind(event_id.to_string())
        .bind(by)
        .bind(reason)
        .bind(member_id)
        .execute(pool)
        .await
        .context("recording who ordered an erasure")?;
    }
    Ok(())
}

/// Erases each of `members` and deletes each one's data key and papers, then ends each kept kind past its days in `keep`.
///
/// One line a member in the order given: what it deleted, `skipped: unknown` for an id the store never had, or
/// `skipped: canary` for the canary. Each member's data key goes too, the unknown's as well (a store restored from
/// before they joined), so nothing sealed with it opens again, in the store or in any backup. The expiries
/// ([`EXPIRIES`]) run whoever left, also on a day with no member.
///
/// # Errors
/// `keep` is not exactly [`EXPIRIES`]' kinds, the store refuses a read or a write, or a key or a paper is not deleted (the members
/// before it are erased; a second run finishes the rest).
pub async fn erase(
    pool: &PgPool,
    keys: &dyn MemberKeys,
    papers: &dyn PaperStore,
    members: &[Uuid],
    keep: &[(String, u16)],
) -> anyhow::Result<Vec<Value>> {
    let expiries = expiries(keep)?;
    let canary = crate::canary::id(pool).await?;
    let mut seen = BTreeSet::new();
    let mut lines = Vec::new();
    for &member_id in members.iter().filter(|member| seen.insert(**member)) {
        if member_id == canary {
            lines.push(json!({ "member_id": member_id, "skipped": "canary" }));
            continue;
        }
        let mut tx = pool.begin().await?;
        let subject: Option<String> =
            sqlx::query_scalar("SELECT zitadel_sub FROM member.member WHERE member_id = $1")
                .bind(member_id)
                .fetch_optional(&mut *tx)
                .await?;
        let Some(subject) = subject else {
            keys.shred(member_id).await?;
            end_paper(papers, member_id, None).await?;
            lines.push(json!({ "member_id": member_id, "skipped": "unknown" }));
            continue;
        };
        let restored = restore_leaving(&mut tx, member_id).await?;
        // The CI's HMAC stays apart for the rejoin check (rejoin_check) before its verification goes.
        sqlx::query(
            "INSERT INTO member.left_identity (member_id, ci_hmac, left_at) \
             SELECT v.member_id, v.ci_hmac, l.left_at FROM member.identity_verification v \
             JOIN LATERAL (SELECT max(left_at) AS left_at FROM member.member_version WHERE member_id = $1) l ON true \
             WHERE v.member_id = $1 AND l.left_at IS NOT NULL ON CONFLICT DO NOTHING",
        )
        .bind(member_id)
        .execute(&mut *tx)
        .await
        .context("keeping the rejoin check")?;
        let mut deleted = serde_json::Map::new();
        for (table, statement) in ERASED {
            let rows = sqlx::query(statement)
                .bind(member_id)
                .execute(&mut *tx)
                .await
                .with_context(|| format!("erasing {table}"))?
                .rows_affected();
            deleted.insert(table.to_owned(), json!(rows));
        }
        tx.commit().await?;
        keys.shred(member_id).await?;
        end_paper(papers, member_id, None).await?;
        let mut line =
            json!({ "member_id": member_id, "zitadel_sub": subject, "deleted": deleted });
        if restored {
            line["left_at_restored"] = json!(true);
        }
        lines.push(line);
    }
    for (kind, statement, days) in expiries {
        let expired = if kind == PAPERS {
            let past = sqlx::query_as(statement)
                .bind(i32::from(days))
                .fetch_all(pool)
                .await?;
            end_papers(pool, papers, past).await
        } else {
            sqlx::query(statement)
                .bind(i32::from(days))
                .execute(pool)
                .await
                .map(|done| done.rows_affected())
                .map_err(anyhow::Error::from)
        }
        .with_context(|| format!("ending {kind} past its period"))?;
        tracing::info!(kind, expired, "kept rows past their period deleted");
    }
    let unneeded = sqlx::query_as(NEEDED_NO_MORE)
        .bind(1_i32)
        .fetch_all(pool)
        .await?;
    end_papers(pool, papers, unneeded)
        .await
        .context("deleting the papers nobody needs painted")?;
    end_left_waiting(pool, papers)
        .await
        .context("deleting the papers of members who left")?;
    end_left_behind(pool, papers)
        .await
        .context("deleting the photos no document has")?;
    Ok(lines)
}

/// Runs `erase`: connects as the erasure role, holds the waiting members as left, records an order and erases the others.
///
/// # Errors
/// The store does not connect, or [`hold_left`], [`ordered`] or [`erase`] fails.
pub async fn run(settings: &EraseSettings) -> anyhow::Result<Vec<Value>> {
    let pool = PgPoolOptions::new()
        // One member's transaction at a time, inside a run's share of the connection budget.
        .max_connections(1)
        .connect(&settings.database_url)
        .await
        .context("the member store does not connect")?;
    let keys = S3MemberKeys::new(&settings.contact_keys).await?;
    let papers = S3Papers::new(&settings.papers).await?;
    let mut lines = hold_left(&pool, &papers, &settings.waiting, &settings.at_once).await?;
    if let (Some(by), Some(reason)) = (&settings.ordered_by, &settings.reason) {
        ordered(&pool, &settings.now, by, reason).await?;
    }
    lines.extend(erase(&pool, &keys, &papers, &settings.members, &settings.keep).await?);
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::{expiries, kept, s3_prefix};

    #[test]
    fn the_kept_kinds_are_exactly_the_stores_expiries() {
        let keep = |pairs: &[(&str, u16)]| -> Vec<(String, u16)> {
            pairs
                .iter()
                .map(|(kind, days)| ((*kind).to_owned(), *days))
                .collect()
        };
        let given = expiries(&keep(&[
            ("consent_record", 1095),
            ("rejoin_check", 365),
            ("ownership_document", 30),
        ]));
        assert_eq!(
            given.ok().map(|all| all
                .iter()
                .map(|(kind, _, days)| (*kind, *days))
                .collect::<Vec<_>>()),
            Some(vec![
                ("rejoin_check", 365),
                ("consent_record", 1095),
                ("ownership_document", 30)
            ])
        );
        assert!(
            expiries(&keep(&[("rejoin_check", 365)])).is_err(),
            "one missing"
        );
        assert!(expiries(&keep(&[
            ("rejoin_check", 365),
            ("consent_record", 1),
            ("rejoin_check", 2)
        ]))
        .is_err());
        assert!(expiries(&keep(&[
            ("rejoin_check", 365),
            ("consent_record", 1),
            ("other", 2)
        ]))
        .is_err());
        assert_eq!(
            kept("rejoin_check=365"),
            Ok(("rejoin_check".to_owned(), 365))
        );
        assert!(kept("rejoin_check").is_err() && kept("rejoin_check=x").is_err());
    }

    #[test]
    fn the_ledger_is_an_s3_prefix() {
        assert_eq!(
            s3_prefix("s3://bucket-1/privacy/erasure/requests/", "the ledger").ok(),
            Some((
                "bucket-1".to_owned(),
                "privacy/erasure/requests/".to_owned()
            ))
        );
        for refused in [
            "s3://bucket-1",
            "s3://bucket-1/requests",
            "s3:///requests/",
            "https://x/y/",
        ] {
            assert!(s3_prefix(refused, "the ledger").is_err(), "{refused}");
        }
    }
}
