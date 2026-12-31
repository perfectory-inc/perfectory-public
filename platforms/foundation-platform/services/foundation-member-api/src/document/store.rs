//! The store of papers and of what was read of them.

use chrono::{DateTime, Utc};
use service_shell::PageQuery;
use sqlx::{types::Json, PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::{
    http::{KindCount, ReadingRow, Show, StaffDocumentFilter, StaffDocumentRow},
    values::Values,
    Kind, MaskingWait, State, UnreadReason,
};
use crate::{staff::names, vault::Vault, Answer};

/// Holds the paper `document_id` for this transaction, or says that another has it: painted, asked to be read again.
///
/// # Errors
/// The store cannot be reached.
pub async fn hold(tx: &mut PgConnection, document_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT pg_try_advisory_xact_lock(hashtextextended('paper:' || $1::text, 0))",
    )
    .bind(document_id)
    .fetch_one(tx)
    .await
}

/// Ends the `tx` that asked to [`hold`] a paper, as `answer` has it, and only then gives it: a transaction merely dropped
/// is undone later, and until then who corrects a refusal and asks again is told that another has the paper.
pub(super) async fn let_go<T>(tx: Transaction<'_, Postgres>, answer: Answer<T>) -> Answer<T> {
    if answer.is_ok() {
        tx.commit().await?;
    } else {
        tx.rollback().await?;
    }
    answer
}

/// Has the machine read `document_id`, for the staff member `by` who asked: whether it was not to be read already.
///
/// # Errors
/// The store cannot be written.
pub async fn ask_to_read(
    tx: &mut PgConnection,
    document_id: Uuid,
    by: Option<&str>,
) -> sqlx::Result<bool> {
    let asked = sqlx::query(
        "INSERT INTO member.document_reading (reading_id, document_id, done_by, by_staff_id) \
         VALUES ($1, $2, 'machine', $3) ON CONFLICT (document_id) WHERE finished_at IS NULL DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(document_id)
    .bind(by)
    .execute(tx)
    .await?;
    Ok(asked.rows_affected() == 1)
}

/// Whether each of `papers` is `member_id`'s own, of its kind, and kept.
///
/// # Errors
/// The store cannot be read.
pub async fn theirs(
    reads: &mut PgConnection,
    member_id: Uuid,
    papers: &[(Uuid, Kind)],
) -> sqlx::Result<bool> {
    for (document_id, kind) in papers {
        let is_theirs: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM member.document \
             WHERE document_id = $1 AND member_id = $2 AND kind = $3 AND stored_at IS NOT NULL)",
        )
        .bind(document_id)
        .bind(member_id)
        .bind(kind)
        .fetch_one(&mut *reads)
        .await?;
        if !is_theirs {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The newest reading of `document_id` that read something, and its sealed values.
///
/// # Errors
/// The store cannot be read.
pub async fn sealed_values(
    reads: &mut PgConnection,
    document_id: Uuid,
) -> sqlx::Result<Option<(Uuid, Vec<u8>)>> {
    sqlx::query_as(
        "SELECT reading_id, read_values FROM member.document_reading \
         WHERE document_id = $1 AND read_values IS NOT NULL ORDER BY recorded_at DESC, reading_id DESC LIMIT 1",
    )
    .bind(document_id)
    .fetch_optional(&mut *reads)
    .await
}

/// What was last read of `document_id`, a paper of `member_id`: nothing while it was never read.
///
/// # Errors
/// The store cannot be read, or the vault cannot open it.
pub async fn values(
    pool: &PgPool,
    vault: &dyn Vault,
    member_id: Uuid,
    document_id: Uuid,
) -> anyhow::Result<Values> {
    let mut reads = pool.acquire().await?;
    let sealed = sealed_values(&mut reads, document_id).await?;
    drop(reads);
    match sealed {
        Some((reading_id, sealed)) => Values::open(vault, member_id, reading_id, &sealed).await,
        None => Ok(Values::default()),
    }
}

/// Whether a resident registration number may still show on the paper `column` names: its newest finished reading waits
/// for staff to paint it, or it has none yet.
#[must_use]
pub fn unpainted(column: &str) -> String {
    format!(
        "coalesce((SELECT r.waits_for IS NOT NULL FROM member.document_reading r \
                   WHERE r.document_id = {column} AND r.finished_at IS NOT NULL \
                   ORDER BY r.finished_at DESC, r.reading_id DESC LIMIT 1), true)"
    )
}

/// How the reading `r` stands, and why it read nothing.
const STATE: &str = "CASE WHEN r.finished_at IS NULL THEN CASE WHEN r.recorded_at < now() - interval '1 hour' \
        THEN 'failed' WHEN r.started_at IS NOT NULL THEN 'reading' ELSE 'waiting' END \
    WHEN r.unread_reason IS NOT NULL THEN 'failed' WHEN cardinality(r.unread_fields) > 0 THEN 'partly_read' \
    ELSE 'read' END AS state, \
    CASE WHEN r.finished_at IS NOT NULL THEN r.unread_reason WHEN r.recorded_at < now() - interval '1 hour' \
        THEN 'no_answer' END AS reason";

/// Every kept paper of the members who have not left, as `stated`: how its newest reading by the machine stands, and by
/// its newest finished reading how its painting does. `attention` is the one rule of what staff are to look at.
fn stated() -> String {
    format!(
        "WITH seen AS ( \
             SELECT d.document_id, d.kind, d.member_id, d.object_key, d.recorded_at, m.state, m.reason, \
                    m.unread_fields, p.pages, p.waits_for, \
                    CASE WHEN p.pages IS NULL THEN 'running' WHEN p.waits_for IS NOT NULL THEN 'waiting' \
                         ELSE 'done' END AS masking \
             FROM member.document d \
             JOIN member.member_current v ON v.member_id = d.member_id AND v.left_at IS NULL \
             JOIN LATERAL (SELECT {STATE}, r.unread_fields FROM member.document_reading r \
                  WHERE r.document_id = d.document_id AND r.done_by = 'machine' \
                  ORDER BY r.recorded_at DESC, r.reading_id DESC LIMIT 1) m ON true \
             LEFT JOIN LATERAL (SELECT r.pages, r.waits_for FROM member.document_reading r \
                  WHERE r.document_id = d.document_id AND r.finished_at IS NOT NULL \
                  ORDER BY r.finished_at DESC, r.reading_id DESC LIMIT 1) p ON true \
             WHERE d.stored_at IS NOT NULL \
         ), stated AS ( \
             SELECT *, state IN ('failed', 'partly_read') OR masking = 'waiting' AS attention, \
                    ARRAY(SELECT c.claim_id FROM member.claim c WHERE c.member_id = seen.member_id AND document_id \
                          IN (c.certificate_id, c.power_of_attorney_id, c.seal_certificate_id) ORDER BY 1) AS claim_ids, \
                    ARRAY(SELECT l.listing_id FROM member.listing_document l \
                          WHERE l.document_id = seen.document_id ORDER BY 1) AS listing_ids \
             FROM seen) "
    )
}

/// The columns of [`Listed`], of `s`, a row of `stated`.
const LISTED: &str = "jsonb_build_object('document_id', s.document_id, 'kind', s.kind, 'recorded_at', s.recorded_at, \
        'member_id', s.member_id, 'state', s.state, 'reason', s.reason, \
        'unread_fields', CASE s.state WHEN 'partly_read' THEN s.unread_fields ELSE ARRAY[]::text[] END, \
        'masking', s.masking, 'masking_waits_for', s.waits_for, \
        'claim_ids', s.claim_ids, 'listing_ids', s.listing_ids) AS shown, \
    s.object_key, s.pages, s.waits_for";

/// A paper's row, and where its pages are.
#[derive(sqlx::FromRow)]
struct Listed {
    shown: Json<StaffDocumentRow>,
    object_key: String,
    pages: Option<i16>,
    waits_for: Option<MaskingWait>,
}

/// The papers `filter` asks for on the page `page`, the newest first, one more than it holds when others follow.
///
/// # Errors
/// The store cannot be read.
pub async fn list(
    pool: &PgPool,
    vault: &dyn Vault,
    filter: &StaffDocumentFilter,
    after: Option<Uuid>,
    page: &PageQuery,
) -> anyhow::Result<Vec<StaffDocumentRow>> {
    let of_one = filter.claim_id.is_some() || filter.listing_id.is_some();
    let every = filter.show.map_or(of_one, |show| show == Show::All);
    let rows: Vec<Listed> = sqlx::query_as(&format!(
        "{} SELECT {LISTED} FROM ( \
             SELECT * FROM stated WHERE ($1 OR attention) AND ($2::text IS NULL OR kind = $2) \
             AND ($3::text IS NULL OR state = $3) AND ($4::uuid IS NULL OR $4 = ANY (claim_ids)) \
             AND ($5::uuid IS NULL OR $5 = ANY (listing_ids)) \
             AND ($6::date IS NULL OR recorded_at >= $6::date::timestamp AT TIME ZONE 'Asia/Seoul') \
             AND ($7::date IS NULL OR recorded_at < ($7::date + 1)::timestamp AT TIME ZONE 'Asia/Seoul') \
             AND ($8::uuid IS NULL OR document_id < $8) ORDER BY document_id DESC LIMIT $9) s \
         ORDER BY s.document_id DESC",
        stated()
    ))
    .bind(every)
    .bind(filter.kind)
    .bind(filter.state)
    .bind(filter.claim_id)
    .bind(filter.listing_id)
    .bind(filter.from)
    .bind(filter.to)
    .bind(after)
    .bind(page.read())
    .fetch_all(pool)
    .await?;
    let rows = named(pool, vault, rows).await?;
    Ok(rows.into_iter().map(|row| row.shown.0).collect())
}

/// `rows` with their members' names.
async fn named(
    pool: &PgPool,
    vault: &dyn Vault,
    mut rows: Vec<Listed>,
) -> sqlx::Result<Vec<Listed>> {
    let of = rows.iter().map(|row| row.shown.member_id).collect();
    let names = names(pool, vault, of).await?;
    for row in &mut rows {
        row.shown.member_name = names.get(&row.shown.member_id).cloned();
    }
    Ok(rows)
}

/// How many papers staff are to look at, and what the last 30 days' came to, a line a kind.
///
/// # Errors
/// The store cannot be read.
pub async fn counts(pool: &PgPool) -> sqlx::Result<(i64, Vec<KindCount>)> {
    let (attention, Json(kinds)): (i64, Json<Vec<KindCount>>) = sqlx::query_as(&format!(
        "{} SELECT (SELECT count(*) FROM stated WHERE attention), \
         (SELECT coalesce(jsonb_agg(to_jsonb(k) ORDER BY k.kind), '[]') FROM ( \
             SELECT kind, count(*) FILTER (WHERE state = 'read') AS read, \
                    count(*) FILTER (WHERE state = 'partly_read') AS partly_read, \
                    count(*) FILTER (WHERE state = 'failed') AS failed \
             FROM stated WHERE recorded_at > now() - interval '30 days' GROUP BY kind) k)",
        stated()
    ))
    .fetch_one(pool)
    .await?;
    Ok((attention, kinds))
}

/// Which papers staff open.
#[derive(Clone, Copy, Debug)]
pub enum Which {
    /// One.
    One(Uuid),
    /// A listing's.
    Listing(Uuid),
    /// A member's.
    Member(Uuid),
}

/// A paper opened.
pub struct Opened {
    /// Its row.
    pub row: StaffDocumentRow,
    /// Its name in the store.
    pub object_key: String,
    /// Its pages and whether they wait for staff to paint them; none while it was not read.
    pub masking: Option<(i16, bool)>,
    /// What was last read of it.
    pub values: Values,
    /// Every time it was read or painted, the newest first.
    pub history: Vec<ReadingRow>,
    /// How often staff had it read again in the last day.
    pub read_again: i64,
}

/// The rows of the papers `which` names, the newest 100, with their members' names.
async fn rows(pool: &PgPool, vault: &dyn Vault, which: Which) -> sqlx::Result<Vec<Listed>> {
    let (of, id) = match which {
        Which::One(id) => ("s.document_id = $1", id),
        Which::Listing(id) => ("$1 = ANY (s.listing_ids)", id),
        Which::Member(id) => ("s.member_id = $1", id),
    };
    let rows: Vec<Listed> = sqlx::query_as(&format!(
        "{} SELECT {LISTED} FROM stated s WHERE {of} ORDER BY s.document_id DESC LIMIT 100",
        stated()
    ))
    .bind(id)
    .fetch_all(pool)
    .await?;
    named(pool, vault, rows).await
}

/// The row of the paper `document_id`; none when it is not kept or its member left.
///
/// # Errors
/// The store cannot be read.
pub async fn row(
    pool: &PgPool,
    vault: &dyn Vault,
    document_id: Uuid,
) -> sqlx::Result<Option<StaffDocumentRow>> {
    let mut rows = rows(pool, vault, Which::One(document_id)).await?;
    Ok(rows.pop().map(|listed| listed.shown.0))
}

/// The papers `which` names, the newest 100.
///
/// # Errors
/// The store cannot be read, or the vault cannot open what was read.
pub async fn open(pool: &PgPool, vault: &dyn Vault, which: Which) -> anyhow::Result<Vec<Opened>> {
    let mut papers = Vec::new();
    for listed in rows(pool, vault, which).await? {
        let row = listed.shown.0;
        let history = history(pool, row.document_id).await?;
        let mut reads = pool.acquire().await?;
        let read_again = read_again(&mut reads, Some(row.document_id)).await?;
        drop(reads);
        papers.push(Opened {
            values: values(pool, vault, row.member_id, row.document_id).await?,
            masking: listed
                .pages
                .map(|pages| (pages, listed.waits_for.is_some())),
            object_key: listed.object_key,
            history,
            read_again,
            row,
        });
    }
    Ok(papers)
}

/// How often staff had papers read again in the last day: `document_id`, or every one.
///
/// # Errors
/// The store cannot be read.
pub async fn read_again(reads: &mut PgConnection, document_id: Option<Uuid>) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT count(*) FROM member.document_reading \
         WHERE done_by = 'machine' AND by_staff_id IS NOT NULL AND recorded_at > now() - interval '1 day' \
           AND ($1::uuid IS NULL OR document_id = $1)",
    )
    .bind(document_id)
    .fetch_one(reads)
    .await
}

/// Whose the kept paper `document_id` is, when they have not left.
///
/// # Errors
/// The store cannot be read.
pub async fn member_of(reads: &mut PgConnection, document_id: Uuid) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT d.member_id FROM member.document d \
         JOIN member.member_current v ON v.member_id = d.member_id AND v.left_at IS NULL \
         WHERE d.document_id = $1 AND d.stored_at IS NOT NULL",
    )
    .bind(document_id)
    .fetch_optional(reads)
    .await
}

/// A paper of `member_id` as they see it: its kind, when it was uploaded, how its reading stands and why it failed.
///
/// # Errors
/// The store cannot be read.
pub async fn mine(
    pool: &PgPool,
    member_id: Uuid,
    document_id: Uuid,
) -> sqlx::Result<Option<(Kind, DateTime<Utc>, State, Option<UnreadReason>)>> {
    sqlx::query_as(&format!(
        "SELECT d.kind, d.recorded_at, {STATE} FROM member.document d \
         JOIN LATERAL (SELECT * FROM member.document_reading \
              WHERE document_id = d.document_id AND done_by = 'machine' \
              ORDER BY recorded_at DESC, reading_id DESC LIMIT 1) r ON true \
         WHERE d.document_id = $1 AND d.member_id = $2 AND d.stored_at IS NOT NULL"
    ))
    .bind(document_id)
    .bind(member_id)
    .fetch_optional(pool)
    .await
}

/// Keeps that the staff member `staff_id` looked at the papers `document_ids` from `listing_id`, which its publishing
/// asks for ([`looked_at`]).
///
/// # Errors
/// The store cannot be written.
pub async fn looked(
    tx: &mut PgConnection,
    document_ids: &[Uuid],
    listing_id: Uuid,
    staff_id: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.listing_document_look (document_id, listing_id, staff_subject) \
         SELECT document_id, $2, $3 FROM unnest($1::uuid[]) AS document_id",
    )
    .bind(document_ids)
    .bind(listing_id)
    .bind(staff_id)
    .execute(tx)
    .await
    .map(|_| ())
}

/// The papers of `listing_id` staff opened from it since `since`: each one's id, whose it is and its kind.
///
/// # Errors
/// The store cannot be read.
pub async fn looked_at(
    pool: &PgPool,
    listing_id: Uuid,
    since: DateTime<Utc>,
) -> sqlx::Result<Vec<(Uuid, Uuid, Kind)>> {
    sqlx::query_as(
        "SELECT DISTINCT d.document_id, d.member_id, d.kind \
         FROM member.listing_document_look l JOIN member.document d USING (document_id) \
         WHERE l.listing_id = $1 AND l.looked_at >= $2 ORDER BY d.document_id",
    )
    .bind(listing_id)
    .bind(since)
    .fetch_all(pool)
    .await
}

/// Whether a paper of `listing_id` may still show a resident registration number.
///
/// # Errors
/// The store cannot be read.
pub async fn one_unpainted(pool: &PgPool, listing_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(&format!(
        "SELECT EXISTS (SELECT FROM member.listing_document l JOIN member.document d USING (document_id) \
                 WHERE l.listing_id = $1 AND {})",
        unpainted("d.document_id")
    ))
    .bind(listing_id)
    .fetch_one(pool)
    .await
}

/// A reading as it is answered.
#[derive(sqlx::FromRow)]
struct Read {
    reading_id: Uuid,
    recorded_at: DateTime<Utc>,
    masked: bool,
    state: State,
    reason: Option<UnreadReason>,
    by_staff_id: Option<String>,
}

async fn history(pool: &PgPool, document_id: Uuid) -> sqlx::Result<Vec<ReadingRow>> {
    let readings: Vec<Read> = sqlx::query_as(&format!(
        "SELECT r.reading_id, r.recorded_at, r.done_by = 'staff' AS masked, {STATE}, r.by_staff_id FROM member.document_reading r \
         WHERE r.document_id = $1 ORDER BY r.recorded_at DESC, r.reading_id DESC"
    ))
    .bind(document_id)
    .fetch_all(pool)
    .await?;
    Ok(readings
        .into_iter()
        .map(|read| ReadingRow {
            reading_id: read.reading_id,
            recorded_at: read.recorded_at,
            masked: read.masked,
            state: read.state,
            reason: read.reason,
            made_by_staff_id: read.by_staff_id,
        })
        .collect())
}
