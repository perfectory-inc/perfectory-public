//! A member's leaving, their return, and the erasure of what they left (config/privacy-retention.contract.json).
//!
//! The erasure ledger, outside every database backup, holds each member's leaving, return and erasing as numbered
//! records written once ([`Step`]), and its newest record says what the member is; the store follows it. Whoever changes
//! a member locks them ([`lock`]), reads their newest record and writes the next number, so of a return and an erasure at
//! the same time one is refused. `DELETE /v1/me` writes a leaving and [`come_back`] a return: from a leaving on
//! every read takes the member for gone.
//!
//! The daily erasure run gives `erase` every member of the ledger, as `foundation_member_erase`, and [`settle`] makes the
//! store say what each one's newest record says, whichever way they differ (a restored database, a write that failed after
//! the ledger's): one who came back stays, one who left within `after_leave_days` is held as left and only the papers of
//! `--at-once` go, and one whose days are over, or who asked not to wait (`--now`, an audit event of who ordered it), is
//! recorded as erasing, which no return follows, and then deleted with their key and papers. A second run deletes nothing
//! more. A member whose ledger does not answer is left as they are and told in their line.

use std::collections::BTreeSet;

use anyhow::{anyhow, bail, Context};
use async_trait::async_trait;
use axum::{extract::State, http::StatusCode};
use chrono::{DateTime, TimeDelta, Utc};
use foundation_shared_kernel::settings::non_blank;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use service_shell::{
    audit::{record, By, Event},
    commit, commit_so_far,
};
use service_shell::{Caller, Joined, Problem};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    audit,
    conversation::UNSENT_KEPT_DAYS,
    deal,
    papers::{Area, PaperStore, S3Papers},
    vault::{MemberKeys, S3MemberKeys},
    Answer, AppState,
};

/// How long each kind of personal data is kept, and the days a member who left may come back in.
const RETENTION: &str = include_str!("../../../config/privacy-retention.contract.json");

/// How many days after a leaving its member is erased, and may come back until then.
///
/// # Errors
/// The contract names none.
pub(crate) fn after_leave_days() -> anyhow::Result<i64> {
    serde_json::from_str::<Value>(RETENTION)?["after_leave_days"]
        .as_i64()
        .context("config/privacy-retention.contract.json has no after_leave_days")
}

/// What a record of the erasure ledger says of its member.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// They left.
    Left,
    /// They came back before their erasing began.
    Returned,
    /// Their erasing began, done or not: they do not come back, and nothing follows it.
    Erasing,
}

/// A record of the erasure ledger. A member's are numbered from 1, and the highest number is the newest whatever the
/// clocks say.
#[derive(Clone, Copy, Debug)]
pub struct Record {
    /// Its place among the member's records.
    pub number: u32,
    /// What it says of them.
    pub step: Step,
    /// When the ledger took it: a leaving's days count from here.
    pub at: DateTime<Utc>,
}

/// Each member's leavings, returns and erasing, outside the store and its backups.
#[async_trait]
pub trait ErasureLedger: Send + Sync {
    /// `member_id`'s newest record, or `None` for one who never left.
    async fn newest(&self, member_id: Uuid) -> anyhow::Result<Option<Record>>;

    /// Writes `step` as `member_id`'s record `number`, or fails: a number already there is never written again.
    async fn append(&self, member_id: Uuid, number: u32, step: Step) -> anyhow::Result<()>;
}

/// The ledger in S3: `<prefix><member_id>/<number>.json`, each written only if absent.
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

    fn key(&self, member_id: Uuid, number: u32) -> String {
        format!("{}{member_id}/{number}.json", self.prefix)
    }
}

/// The body of a record.
#[derive(Serialize, Deserialize)]
struct Written {
    member_id: Uuid,
    step: Step,
}

#[async_trait]
impl ErasureLedger for S3Ledger {
    async fn newest(&self, member_id: Uuid) -> anyhow::Result<Option<Record>> {
        let prefix = format!("{}{member_id}/", self.prefix);
        let mut pages = self
            .client
            .list_objects_v2()
            .bucket(&self.bucket)
            .prefix(&prefix)
            .into_paginator()
            .send();
        let mut newest = None;
        while let Some(page) = pages.next().await {
            for object in page.context("listing the erasure ledger")?.contents() {
                let name = object.key().unwrap_or_default();
                let number: u32 = name
                    .strip_prefix(&prefix)
                    .and_then(|name| name.strip_suffix(".json"))
                    .and_then(|number| number.parse().ok())
                    .with_context(|| format!("{name} is no record of the erasure ledger"))?;
                newest = newest.max(Some(number));
            }
        }
        let Some(number) = newest else {
            return Ok(None);
        };
        let object = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(self.key(member_id, number))
            .send()
            .await
            .context("reading the erasure ledger")?;
        let at = object
            .last_modified()
            .and_then(|at| DateTime::from_timestamp(at.secs(), 0))
            .context("a record of the erasure ledger has no time")?;
        let body = object
            .body
            .collect()
            .await
            .context("reading the erasure ledger")?;
        let written: Written = serde_json::from_slice(&body.into_bytes())
            .context("a record of the erasure ledger does not read")?;
        Ok(Some(Record {
            number,
            step: written.step,
            at,
        }))
    }

    async fn append(&self, member_id: Uuid, number: u32, step: Step) -> anyhow::Result<()> {
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(self.key(member_id, number))
            .content_type("application/json")
            .body(serde_json::to_vec(&Written { member_id, step })?.into())
            .if_none_match("*")
            .send()
            .await
            .context("writing the erasure ledger")?;
        Ok(())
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

/// A client of no account's, for what it signs alone.
#[cfg(test)]
pub(crate) fn synthetic_client() -> aws_sdk_s3::Client {
    use aws_sdk_s3::config::{BehaviorVersion, Config, Credentials, Region};
    let credentials = Credentials::new("synthetic", "synthetic", None, None, "test");
    let config = Config::builder()
        .behavior_version(BehaviorVersion::latest())
        .region(Region::new("ap-northeast-2"))
        .credentials_provider(credentials)
        .build();
    aws_sdk_s3::Client::from_conf(config)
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

/// Holds `member_id` until `tx` ends: one leaving, return or erasing of a member at a time, from reading their newest
/// record to the store's row. An advisory lock, for the erasure role may lock no row of a member.
///
/// Their places are held first ([`crate::membership::store::hold`]), as whoever changes those does: the member's row and
/// their organizations' are then written by one at a time, in whichever order each writes them.
pub(crate) async fn lock(tx: &mut PgConnection, member_id: Uuid) -> sqlx::Result<()> {
    crate::membership::store::hold(tx, member_id).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('member_ledger:' || $1::text, 0))")
        .bind(member_id)
        .execute(tx)
        .await?;
    Ok(())
}

/// Appends the version that makes `member_id` one who left, or one who is here, unless the newest says so already: a
/// copy of it with `left_at` set or empty. Their requests end with their leaving, and stay ended when they come back.
/// The version it appended, if it appended one.
async fn follow(tx: &mut PgConnection, member_id: Uuid, leaves: bool) -> sqlx::Result<Option<i32>> {
    if leaves {
        // First, for the import role writes nothing of one who left.
        let reason = deal::EndReason::MemberLeft;
        deal::store::end(tx, member_id, None, deal::Actor::Member, reason).await?;
    }
    sqlx::query_scalar(
        "INSERT INTO member.member_version (member_id, version, kind, contact_id, left_at) \
         SELECT member_id, version + 1, kind, contact_id, CASE WHEN $2 THEN now() END \
         FROM (SELECT * FROM member.member_version WHERE member_id = $1 ORDER BY version DESC LIMIT 1) newest \
         WHERE (left_at IS NOT NULL) <> $2 RETURNING version",
    )
    .bind(member_id)
    .bind(leaves)
    .fetch_optional(tx)
    .await
}

/// Records in the ledger, then in `tx`, that `member_id` left. The version it appended, if they had not left already.
///
/// The connection waits for the ledger: a return let in between the two would leave the store saying otherwise.
pub(crate) async fn leave_in(
    tx: &mut PgConnection,
    ledger: &dyn ErasureLedger,
    member_id: Uuid,
) -> anyhow::Result<Option<i32>> {
    lock(tx, member_id).await?;
    let newest = ledger.newest(member_id).await?;
    if newest.is_none_or(|newest| newest.step == Step::Returned) {
        let number = newest.map_or(1, |newest| newest.number + 1);
        ledger.append(member_id, number, Step::Left).await?;
    }
    Ok(follow(tx, member_id, true).await?)
}

/// 탈퇴: 삭제 원장에 요청을 남기고 탈퇴 판을 쌓는다. 이때부터 회원은 없는 사람이다. 연락처·관심·알림·사무소 소속은 정해 둔 기간(privacy-retention 계약의 `after_leave_days`) 동안 누구에게도 보이지 않게 두었다가 매일 도는 삭제 run 이 지운다.
#[utoipa::path(
    delete,
    path = "/v1/me",
    operation_id = "leave",
    responses(
        (status = 202, description = "탈퇴를 받았다. 지우기는 정해 둔 기간이 지난 뒤의 삭제 run 에서 끝난다."),
    )
)]
pub(crate) async fn leave(
    State(state): State<AppState>,
    caller: Caller<Joined>,
) -> Answer<StatusCode> {
    left(&state.pool, state.ledger.as_ref(), caller.member_id)
        .await
        .map_err(Problem::unavailable)?;
    Ok(StatusCode::ACCEPTED)
}

/// Records that `member_id` left, with its audit event of source `member` (`member.withdraw`; what the erasure run makes
/// the store follow is `member.leave` or `member.return` of source `erasure`).
///
/// # Errors
/// The ledger or the store refuses the read or the write.
pub async fn left(
    pool: &PgPool,
    ledger: &dyn ErasureLedger,
    member_id: Uuid,
) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    deal::store::tell_a_seller_withdraws(&mut tx, member_id, None).await?;
    if let Some(version) = leave_in(&mut tx, ledger, member_id).await? {
        audit(
            &mut tx,
            "member.withdraw",
            &format!("member:{member_id}"),
            &member_id.to_string(),
            &json!({ "version": version }),
        )
        .await?;
    }
    Ok(commit_so_far(tx).await?)
}

/// Brings `member_id`, who left, back as they were, with its audit event `member.rejoin`. Whether they are here now:
/// not one whose erasing began, nor one who never left.
///
/// Who asks has proven who they are (their identity verification). Their closed listings and the papers of `at_once`
/// stay gone, and a suspension of theirs stands.
///
/// # Errors
/// The ledger or the store refuses the read or the write.
pub async fn come_back(
    pool: &PgPool,
    ledger: &dyn ErasureLedger,
    member_id: Uuid,
) -> anyhow::Result<bool> {
    let mut tx = pool.begin().await?;
    lock(&mut tx, member_id).await?;
    match ledger.newest(member_id).await? {
        Some(Record {
            step: Step::Left,
            number,
            ..
        }) => {
            ledger.append(member_id, number + 1, Step::Returned).await?;
        }
        Some(Record {
            step: Step::Returned,
            ..
        }) => {}
        Some(Record {
            step: Step::Erasing,
            ..
        })
        | None => return Ok(false),
    }
    if let Some(version) = follow(&mut tx, member_id, false).await? {
        audit(
            &mut tx,
            "member.rejoin",
            &format!("member:{member_id}"),
            &member_id.to_string(),
            &json!({ "version": version }),
        )
        .await?;
    }
    commit_so_far(tx).await?;
    Ok(true)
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
    /// The erasure ledger (`s3://<bucket>/<requests prefix>`).
    #[arg(long = "erasure-ledger", env = foundation_shared_kernel::settings::names::MEMBER_API_ERASURE_LEDGER, value_parser = non_blank)]
    pub erasure_ledger: String,
    /// `<kind>=<days>` for each kind of `config/privacy-retention.contract.json` this store keeps after a leaving
    /// (`on_leave: keep`), which the erasure run passes: each must be one of [`EXPIRIES`], and every one of them given.
    #[arg(long = "keep", value_parser = kept)]
    pub keep: Vec<(String, u16)>,
    /// How many days after a leaving its member is erased (the contract's `after_leave_days`).
    #[arg(long = "after-leave-days")]
    pub after_leave_days: u16,
    /// A kind of paper that waits for no days once its member left (the contract's `at_once`).
    #[arg(long = "at-once", value_parser = non_blank)]
    pub at_once: Vec<String>,
    /// One of `members` whose days are not over, erased because they asked for it.
    #[arg(long = "now", requires = "ordered_by")]
    pub now: Vec<Uuid>,
    /// The person who started that run (`github:<id>`), for the audit event.
    #[arg(long = "ordered-by", value_parser = non_blank)]
    pub ordered_by: Option<String>,
    /// Every member the erasure ledger holds a record of; with none the run only ends the kept kinds past their period.
    pub members: Vec<Uuid>,
}

/// The kinds this store ends by their days, by their retention contract name, and what ends each.
///
/// Each ends once its days (`$1`) are past: the rejoin checks by when the member left, the consents of a member who is
/// gone once their leaving is that old (one who came back keeps theirs), the sign-ins and sign-outs by their own time,
/// whoever left, the reports of messages by their decision, or by their filing when none was made, what staff said of a
/// mail by when the mail came, for its bucket deletes it then, and the papers
/// ([`PAPERS`]: what this statement names, each with its file) of listings and business claims once every listing they
/// are on has been closed that long and every claim naming them was decided that long ago (the claim and its decisions
/// stay, naming the paper by id).
pub const EXPIRIES: [(&str, &str); 6] = [
    (
        "rejoin_check",
        "DELETE FROM member.left_identity WHERE left_at < now() - make_interval(days => $1)",
    ),
    (
        "consent_record",
        "DELETE FROM member.consent WHERE member_id IN \
         (SELECT member_id FROM member.member WHERE left_at < now() - make_interval(days => $1))",
    ),
    (
        "ownership_document",
        // Each table is read once: a claim's papers are looked for by theirs, never the claims once for each paper.
        "WITH brought AS (SELECT p.document_id, c.claim_id, c.state FROM member.claim c \
             CROSS JOIN LATERAL (VALUES (c.power_of_attorney_id), (c.seal_certificate_id)) p (document_id) \
             WHERE p.document_id IS NOT NULL) \
         SELECT d.document_id, d.member_id, d.object_key FROM member.document d \
         WHERE (d.document_id IN (SELECT l.document_id FROM member.listing_document l) \
             OR d.document_id IN (SELECT b.document_id FROM brought b)) \
         AND NOT EXISTS (SELECT 1 FROM member.listing_document l JOIN listing.listing_of o USING (listing_id) \
             WHERE l.document_id = d.document_id \
             AND (o.closed_at IS NULL OR o.closed_at >= now() - make_interval(days => $1))) \
         AND NOT EXISTS (SELECT 1 FROM brought b WHERE b.document_id = d.document_id \
             AND (b.state NOT IN ('joined', 'refused') OR EXISTS (SELECT 1 FROM member.claim_decision r \
                 WHERE r.claim_id = b.claim_id AND r.recorded_at >= now() - make_interval(days => $1))))",
    ),
    (
        "access_record",
        "DELETE FROM member.access_record WHERE recorded_at < now() - make_interval(days => $1)",
    ),
    (
        "dispute_record",
        "DELETE FROM member.conversation_report r WHERE coalesce((SELECT d.decided_at \
             FROM member.conversation_report_decision d WHERE d.report_id = r.report_id), r.reported_at) \
             < now() - make_interval(days => $1)",
    ),
    (
        "dispute_record",
        "DELETE FROM member.inquiry_done WHERE received_at < now() - make_interval(days => $1)",
    ),
];

/// A closed listing's or a decided claim's papers (a title deed, an agent's power of attorney and seal certificate).
const PAPERS: &str = EXPIRIES[2].0;

/// What a paper's rows are deleted by, after its file: every reading of it, with all that was read, goes with it.
const PAPER_ROWS: [&str; 2] = [
    "DELETE FROM member.listing_document WHERE document_id = $1",
    "DELETE FROM member.document WHERE document_id = $1",
];

/// The uploads that broke off: their file may be there, and nobody can use them. A day old, so none is still going.
const LEFT_BEHIND: &str = "SELECT document_id, member_id, object_key FROM member.document \
     WHERE stored_at IS NULL AND recorded_at < now() - interval '1 day'";

/// Whether the message `m` was taken back `$1` days ago, and no report of it waits for its decision.
macro_rules! long_unsent {
    () => {
        "(m.unsent_at < now() - make_interval(days => $1) AND NOT EXISTS (SELECT FROM member.conversation_report r \
          WHERE r.message_id = m.message_id AND NOT EXISTS (SELECT FROM member.conversation_report_decision d \
              WHERE d.report_id = r.report_id)))"
    };
}

/// The photos of a conversation no one will see: uploaded and never sent, a day old, for none is sent past half of one
/// ([`crate::conversation::photo`]), and those of a message long taken back.
const UNSEEN: &str = concat!(
    "SELECT p.photo_id, coalesce(p.member_id, c.seeker_member_id) \
     FROM member.conversation_photo p JOIN member.conversation c ON c.conversation_id = p.conversation_id \
     LEFT JOIN member.conversation_message m ON m.message_id = p.message_id \
     WHERE (p.message_id IS NULL AND p.recorded_at < now() - interval '1 day') OR ",
    long_unsent!()
);

/// Deletes the messages long taken back, once their photos are gone.
const UNSENT: &str = concat!(
    "DELETE FROM member.conversation_message m WHERE ",
    long_unsent!(),
    " AND NOT EXISTS (SELECT FROM member.conversation_photo p WHERE p.message_id = m.message_id)"
);

/// Why the paper `d` waits for staff to paint it, if it does.
macro_rules! waits_for {
    () => {
        "(SELECT r.waits_for FROM member.document_reading r \
          WHERE r.document_id = d.document_id AND r.finished_at IS NOT NULL \
          ORDER BY r.finished_at DESC, r.reading_id DESC LIMIT 1)"
    };
}

/// The papers staff were to paint that nobody needs painted now, named as [`PAPERS`]' are: uploaded over `$1` days ago for
/// a listing that closed or a claim that was decided, or for neither. What an old member held there is for staff to paint.
const NEEDED_NO_MORE: &str = concat!(
    "SELECT d.document_id, d.member_id, d.object_key FROM member.document d WHERE ",
    waits_for!(),
    " IS NOT NULL \
     AND d.source = 'upload' AND d.kind IN ('power_of_attorney', 'seal_certificate', 'title_deed') \
     AND d.recorded_at < now() - make_interval(days => $1) \
     AND NOT EXISTS (SELECT 1 FROM member.listing_document l JOIN listing.listing_of o USING (listing_id) \
         WHERE l.document_id = d.document_id AND o.closed_at IS NULL) \
     AND NOT EXISTS (SELECT 1 FROM member.claim c \
         WHERE d.document_id IN (c.power_of_attorney_id, c.seal_certificate_id) \
         AND c.state NOT IN ('joined', 'refused'))"
);

/// The members who left with a paper staff were to paint.
const LEFT_WAITING: &str = concat!(
    "SELECT DISTINCT d.member_id FROM member.document d WHERE ",
    waits_for!(),
    " IS NOT NULL \
     AND EXISTS (SELECT FROM member.member m WHERE m.member_id = d.member_id AND m.left_at IS NOT NULL)"
);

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
        commit(tx).await?;
        ended += 1;
    }
    Ok(ended)
}

/// Deletes the photos [`UNSEEN`] names, each one's files and then its row, and then the messages of [`UNSENT`].
async fn end_unsent(pool: &PgPool, papers: &dyn PaperStore) -> anyhow::Result<()> {
    let unseen: Vec<(Uuid, Uuid)> = sqlx::query_as(UNSEEN)
        .bind(UNSENT_KEPT_DAYS)
        .fetch_all(pool)
        .await?;
    for (photo_id, member_id) in unseen {
        papers
            .delete(Area::Said, member_id, Some(&photo_id.to_string()))
            .await?;
        sqlx::query("DELETE FROM member.conversation_photo WHERE photo_id = $1")
            .bind(photo_id)
            .execute(pool)
            .await?;
    }
    sqlx::query(UNSENT)
        .bind(UNSENT_KEPT_DAYS)
        .execute(pool)
        .await?;
    Ok(())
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
/// A notification the member caused goes with theirs.
pub const ERASED: [(&str, &str); 19] = [
        ("notification", "DELETE FROM member.notification WHERE member_id = $1 OR actor_member_id = $1"),
        ("interest_version", "DELETE FROM member.interest_version WHERE member_id = $1"),
        // The place each version is the newest of goes with it, as a claim's decisions and a paper's readings do.
        ("membership_version", "DELETE FROM member.membership_version WHERE member_id = $1"),
        ("refused_attempt", "DELETE FROM member.refused_attempt WHERE member_id = $1"),
        ("claim", "DELETE FROM member.claim WHERE member_id = $1"),
        ("listing_document", "DELETE FROM member.listing_document WHERE document_id IN \
          (SELECT document_id FROM member.document WHERE member_id = $1)"),
        ("document", "DELETE FROM member.document WHERE member_id = $1"),
        // The photos of what the next line deletes, whose files go with their papers.
        ("conversation_photo", "DELETE FROM member.conversation_photo WHERE member_id = $1 OR (staff_id IS NOT NULL \
          AND conversation_id IN (SELECT conversation_id FROM member.conversation WHERE seeker_member_id = $1))"),
        // What they wrote, and what staff wrote them, which their key alone opens. What another member wrote them stays that
        // member's, beside no name.
        ("conversation_message", "DELETE FROM member.conversation_message WHERE member_id = $1 OR (staff_id IS NOT NULL \
          AND conversation_id IN (SELECT conversation_id FROM member.conversation WHERE seeker_member_id = $1))"),
        ("alias", "DELETE FROM member.alias WHERE member_id = $1"),
        // What they said in reporting a message; the report stays, by ids alone.
        ("conversation_report_memo", "DELETE FROM member.conversation_report_memo WHERE member_id = $1"),
        ("saved_reply", "DELETE FROM member.saved_reply WHERE member_id = $1"),
        // Its steps, the listings sent for it and its conversation go with it.
        ("deal_request", "DELETE FROM member.deal_request WHERE member_id = $1"),
        // One about a listing goes with the last of its words: a photo the other side never sent goes with its files first.
        ("conversation", "DELETE FROM member.conversation c WHERE (c.seeker_member_id = $1 OR c.holder_member_id = $1) \
          AND NOT EXISTS (SELECT FROM member.conversation_message m WHERE m.conversation_id = c.conversation_id) \
          AND NOT EXISTS (SELECT FROM member.conversation_photo p WHERE p.conversation_id = c.conversation_id)"),
        ("paper_statement", "DELETE FROM member.paper_statement WHERE member_id = $1"),
        ("member_suspension", "DELETE FROM member.member_suspension WHERE member_id = $1"),
        ("identity_verification", "DELETE FROM member.identity_verification WHERE member_id = $1"),
        // The account they were made for stays, the mark the import finds them by; the others merged into it go.
        ("gongzzang_import", "DELETE FROM member.gongzzang_import WHERE member_id = $1 AND merged"),
        ("contact_version", "DELETE FROM member.contact_version WHERE member_id = $1 OR contact_id IN \
          (SELECT contact_id FROM member.member_version WHERE member_id = $1 AND contact_id IS NOT NULL)"),
];

/// Makes the store say what the ledger says of `member_id` ([`follow`]), with an audit event of source `erasure` when it
/// did not. Whether it did not.
async fn restore(tx: &mut PgConnection, member_id: Uuid, leaves: bool) -> sqlx::Result<bool> {
    let Some(version) = follow(tx, member_id, leaves).await? else {
        return Ok(false);
    };
    let after = json!({ "version": version, "restored": true });
    let event = Event {
        source: "erasure",
        action: if leaves {
            "member.leave"
        } else {
            "member.return"
        },
        operation: "modify",
        by: By::Program("erase"),
        to: ("member", &member_id.to_string()),
        before: None,
        after: Some(&after),
    };
    record(tx, &event).await?;
    Ok(true)
}

/// A person's order to erase members before their days are over.
pub struct Order<'a> {
    /// Who asked to be erased now.
    pub members: &'a [Uuid],
    /// Who gave it (`github:<id>`).
    pub by: &'a str,
}

/// Records `order`'s erasing of `member_id`, if the store knows them: an audit event of source `erasure`. It says no
/// word of why: such an order has one reason, that they asked, and what is written there stays after they are erased.
async fn ordered(tx: &mut PgConnection, member_id: Uuid, order: &Order<'_>) -> anyhow::Result<()> {
    let known: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM member.member WHERE member_id = $1)")
            .bind(member_id)
            .fetch_one(&mut *tx)
            .await?;
    if known {
        let event = Event {
            source: "erasure",
            action: "member.erase",
            operation: "remove",
            by: By::Order(order.by),
            to: ("member", &member_id.to_string()),
            before: None,
            after: None,
        };
        record(tx, &event)
            .await
            .context("recording who ordered an erasure")?;
    }
    Ok(())
}

/// Where a member's data is, and the ledger that says what they are.
pub struct Stores<'a> {
    /// The member store, as the erasure role.
    pub pool: &'a PgPool,
    /// What each member is.
    pub ledger: &'a dyn ErasureLedger,
    /// Each member's data key.
    pub keys: &'a dyn MemberKeys,
    /// Each member's papers.
    pub papers: &'a dyn PaperStore,
}

/// When a member who left is erased, and what does not wait for it.
pub struct Terms<'a> {
    /// The contract's `after_leave_days`.
    pub after_leave_days: u16,
    /// The kinds of paper of the contract's `at_once`.
    pub at_once: &'a [String],
    /// Who asked not to wait, if a person started this run for them.
    pub order: Option<Order<'a>>,
}

/// Makes each of `members` what the ledger's newest record says of them, one at a time under their [`lock`].
///
/// One line a member, in the order given:
/// - one who came back, `returned`;
/// - one whose days are not over, `waiting`, with how many `papers` of `at_once` went;
/// - one erased, now or before: how many rows went from each table (`deleted`) and their `zitadel_sub`;
/// - `skipped: unknown` for an id the store never had (a store restored from before they joined), whose key and papers
///   go all the same once their days are over, and `skipped: canary`;
/// - `unreadable` for one whose ledger did not answer, of whom nothing changes.
///
/// `restored` when the store had said otherwise.
///
/// # Errors
/// The store refuses a read or a write, or a key or a paper is not deleted (the members before it are done; a second
/// run finishes the rest).
pub async fn settle(
    stores: &Stores<'_>,
    members: &[Uuid],
    terms: &Terms<'_>,
) -> anyhow::Result<Vec<Value>> {
    let canary = crate::canary::id(stores.pool).await?;
    let mut seen = BTreeSet::new();
    let mut lines = Vec::new();
    for &member_id in members.iter().filter(|member| seen.insert(**member)) {
        let mut line = if member_id == canary {
            json!({ "skipped": "canary" })
        } else {
            settle_one(stores, member_id, terms).await?
        };
        line["member_id"] = json!(member_id);
        lines.push(line);
    }
    Ok(lines)
}

/// [`settle`] for one member: their line, but its `member_id`.
async fn settle_one(
    stores: &Stores<'_>,
    member_id: Uuid,
    terms: &Terms<'_>,
) -> anyhow::Result<Value> {
    let unreadable = |error: &anyhow::Error| {
        tracing::error!(%member_id, error = format!("{error:#}"), "the erasure ledger failed: nothing of the member changes");
        json!({ "unreadable": true })
    };
    let mut tx = stores.pool.begin().await?;
    lock(&mut tx, member_id).await?;
    let record = match stores.ledger.newest(member_id).await {
        Ok(Some(record)) => record,
        Ok(None) => {
            return Ok(unreadable(&anyhow!(
                "it lists the member and holds no record"
            )))
        }
        Err(error) => return Ok(unreadable(&error)),
    };
    let subject: Option<String> =
        sqlx::query_scalar("SELECT zitadel_sub FROM member.member WHERE member_id = $1")
            .bind(member_id)
            .fetch_optional(&mut *tx)
            .await?;
    if record.step == Step::Returned {
        if subject.is_none() {
            return Ok(json!({ "skipped": "unknown" }));
        }
        let restored = restore(&mut tx, member_id, false).await?;
        commit(tx).await?;
        return Ok(json!({ "returned": true, "restored": restored }));
    }
    let order = terms
        .order
        .as_ref()
        .filter(|order| order.members.contains(&member_id));
    let over = record.at + TimeDelta::days(terms.after_leave_days.into()) <= Utc::now();
    if record.step == Step::Left && !over && order.is_none() {
        if subject.is_none() {
            return Ok(json!({ "skipped": "unknown" }));
        }
        return hold(stores, tx, member_id, terms.at_once).await;
    }
    // Before anything is deleted: from here on they do not come back, also when this run stops halfway.
    if record.step == Step::Left {
        let begun = stores
            .ledger
            .append(member_id, record.number + 1, Step::Erasing)
            .await;
        if let Err(error) = begun {
            return Ok(unreadable(&error));
        }
    }
    if let Some(order) = order {
        ordered(&mut tx, member_id, order).await?;
    }
    let line = if let Some(subject) = subject {
        let restored = restore(&mut tx, member_id, true).await?;
        let deleted = erase_rows(&mut tx, member_id).await?;
        json!({ "zitadel_sub": subject, "restored": restored, "deleted": deleted })
    } else {
        json!({ "skipped": "unknown" })
    };
    commit(tx).await?;
    stores.keys.shred(member_id).await?;
    end_paper(stores.papers, member_id, None).await?;
    Ok(line)
}

/// Holds `member_id` as left and deletes nothing of theirs but the papers of a kind in `at_once`: their line.
async fn hold(
    stores: &Stores<'_>,
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
    member_id: Uuid,
    at_once: &[String],
) -> anyhow::Result<Value> {
    let restored = restore(&mut tx, member_id, true).await?;
    let past = sqlx::query_as(
        "SELECT document_id, member_id, object_key FROM member.document \
         WHERE member_id = $1 AND kind = ANY($2)",
    )
    .bind(member_id)
    .bind(at_once)
    .fetch_all(&mut *tx)
    .await?;
    commit(tx).await?;
    let ended = end_papers(stores.pool, stores.papers, past).await?;
    Ok(json!({ "waiting": true, "restored": restored, "papers": ended }))
}

/// Deletes `member_id`'s rows of [`ERASED`]: how many went from each table.
async fn erase_rows(
    tx: &mut PgConnection,
    member_id: Uuid,
) -> anyhow::Result<serde_json::Map<String, Value>> {
    // The CI's HMAC stays apart for the rejoin check (rejoin_check) before its verification goes, with a suspension that
    // has not ended (`suspension::carry`).
    sqlx::query(
        "INSERT INTO member.left_identity (member_id, ci_hmac, left_at, suspended_until, suspension_rule) \
         SELECT m.member_id, v.ci_hmac, m.left_at, m.suspended_until, m.suspension_rule \
         FROM member.identity_verification v JOIN member.member m USING (member_id) \
         WHERE m.member_id = $1 AND m.left_at IS NOT NULL ON CONFLICT DO NOTHING",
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
    Ok(deleted)
}

/// Ends each kept kind past its days in `keep` ([`EXPIRIES`]), the papers nobody needs and the notifications no one is
/// shown, whoever left.
///
/// # Errors
/// `keep` is not exactly [`EXPIRIES`]' kinds, the store refuses a read or a write, or a paper is not deleted.
pub async fn end_past(
    pool: &PgPool,
    papers: &dyn PaperStore,
    keep: &[(String, u16)],
) -> anyhow::Result<()> {
    for (kind, statement, days) in expiries(keep)? {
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
    let left_behind = sqlx::query_as(LEFT_BEHIND).fetch_all(pool).await?;
    end_papers(pool, papers, left_behind)
        .await
        .context("deleting the uploads that broke off")?;
    end_unsent(pool, papers)
        .await
        .context("deleting the photos never sent and the messages taken back")?;
    sqlx::query(crate::access::PAST)
        .execute(pool)
        .await
        .context("deleting the counts of wrong passwords")?;
    sqlx::query(crate::inbox::PAST)
        .execute(pool)
        .await
        .context("deleting the notifications of over a year ago")?;
    Ok(())
}

/// Runs `erase`: connects as the erasure role, settles every member of the ledger and ends what is past its days.
///
/// # Errors
/// The settings do not hold, the store does not connect, or [`settle`] or [`end_past`] fails.
pub async fn run(settings: &EraseSettings) -> anyhow::Result<Vec<Value>> {
    // Refused before anyone is erased.
    expiries(&settings.keep)?;
    // One member's transaction at a time, inside a run's share of the connection budget.
    let pool = service_shell::store(&settings.database_url, 1).await?;
    let papers = S3Papers::new(&settings.papers).await?;
    let stores = Stores {
        pool: &pool,
        ledger: &S3Ledger::new(&settings.erasure_ledger).await?,
        keys: &S3MemberKeys::new(&settings.contact_keys).await?,
        papers: &papers,
    };
    let order = settings.ordered_by.as_deref().map(|by| Order {
        members: &settings.now,
        by,
    });
    let terms = Terms {
        after_leave_days: settings.after_leave_days,
        at_once: &settings.at_once,
        order,
    };
    let lines = settle(&stores, &settings.members, &terms).await?;
    end_past(&pool, &papers, &settings.keep).await?;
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
            ("access_record", 730),
            ("dispute_record", 1095),
        ]));
        assert_eq!(
            given.ok().map(|all| all
                .iter()
                .map(|(kind, _, days)| (*kind, *days))
                .collect::<Vec<_>>()),
            Some(vec![
                ("rejoin_check", 365),
                ("consent_record", 1095),
                ("ownership_document", 30),
                ("access_record", 730),
                ("dispute_record", 1095),
                ("dispute_record", 1095)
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
