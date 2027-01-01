//! Rows of the member schema the tests write themselves.

use std::time::Duration;

use foundation_disposable_database::TestResult;
use foundation_member_api::{
    me,
    membership::Role,
    openapi_document,
    organization::{store, Kind},
    tell_listing_news,
};
use service_shell::Standing;
use sqlx::{PgExecutor, PgPool};
use uuid::Uuid;

/// The district of every synthetic office.
pub const SIGUNGU: &str = "99999";

/// The member who signs in as `subject`, is not suspended and has not left, and whether they are verified.
pub async fn acting(pool: &PgPool, subject: &str) -> sqlx::Result<Option<(Uuid, bool)>> {
    let known = me::known(pool, subject).await?;
    Ok(known
        .filter(|known| matches!(known.standing, Standing::Acting | Standing::Unverified))
        .map(|known| (known.member_id, matches!(known.standing, Standing::Acting))))
}

/// How many contacts and members are now something else than the newest version of their history says, and how many
/// organizations stand otherwise than they are counted.
pub async fn not_the_newest(pool: &PgPool) -> sqlx::Result<i64> {
    const CONTACT: &str = "contact_id, version, member_id, name, email, phone, phone_lookup, email_lookup, by_import, recorded_at";
    const MEMBER: &str = "member_id, version, kind, contact_id, left_at";
    let apart = |now: &str, newest: &str| {
        format!("SELECT count(*) AS n FROM (({now} EXCEPT {newest}) UNION ALL ({newest} EXCEPT {now})) apart")
    };
    let contacts = apart(
        &format!("SELECT {CONTACT} FROM member.contact"),
        &format!("(SELECT DISTINCT ON (contact_id) {CONTACT} FROM member.contact_version ORDER BY contact_id, version DESC)"),
    );
    let members = apart(
        &format!("SELECT {MEMBER} FROM member.member WHERE version IS NOT NULL"),
        &format!("(SELECT DISTINCT ON (member_id) {MEMBER} FROM member.member_version ORDER BY member_id, version DESC)"),
    );
    let emails =
        "SELECT count(*) AS n FROM member.member m LEFT JOIN member.contact c USING (contact_id) \
                  WHERE m.sign_in_email IS DISTINCT FROM c.email_lookup";
    let organizations = "SELECT count(*) AS n FROM member.organization o JOIN member.organization_standing s USING (organization_id) \
                         JOIN member.organization_acting a USING (organization_id) \
                         WHERE (o.standing, o.said, o.name, o.acting_from) IS DISTINCT FROM (s.standing, s.said, s.name, a.acting_from)";
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT sum(n)::bigint FROM ({contacts} UNION ALL {members} UNION ALL {emails} UNION ALL {organizations}) counted"
    )))
    .fetch_one(pool)
    .await
}

/// Takes the newest version of `member_id` back, as a restore of the store to before it does.
pub async fn forget(pool: &PgPool, member_id: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "WITH newest AS (DELETE FROM member.member_version v WHERE v.member_id = $1 AND v.version = \
             (SELECT max(version) FROM member.member_version WHERE member_id = $1) RETURNING v.version) \
         UPDATE member.member m SET version = v.version, kind = v.kind, contact_id = v.contact_id, left_at = v.left_at \
         FROM member.member_version v, newest \
         WHERE m.member_id = $1 AND v.member_id = $1 AND v.version = newest.version - 1",
    )
    .bind(member_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// The notifications whose kind or target kind is no word of the published document: the table takes any.
pub async fn told_in_other_words(pool: &PgPool) -> TestResult<Vec<(String, String)>> {
    let document = openapi_document()?;
    let words = |property: &str| -> TestResult<Vec<String>> {
        let words =
            &document["components"]["schemas"]["Notification"]["properties"][property]["enum"];
        Ok(serde_json::from_value(words.clone())?)
    };
    Ok(sqlx::query_as(
        "SELECT DISTINCT kind, target_kind FROM member.notification \
         WHERE kind <> ALL ($1) OR target_kind <> ALL ($2)",
    )
    .bind(words("kind")?)
    .bind(words("target_kind")?)
    .fetch_all(pool)
    .await?)
}

/// What `member_id` was told became of their places, oldest first: the role after what gave them one.
pub async fn told_of_places(pool: &PgPool, member_id: Uuid) -> TestResult<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT concat_ws(' ', target_kind, detail->>'place', detail->>'role') FROM member.notification \
         WHERE member_id = $1 AND kind = 'membership_changed' ORDER BY notification_id",
    )
    .bind(member_id)
    .fetch_all(pool)
    .await?)
}

/// The office numbered `number`, or the business whose workplace `number` is, made when there is none.
pub async fn organization(pool: &PgPool, kind: Kind, number: &str) -> TestResult<Uuid> {
    let mut tx = pool.begin().await?;
    let organization_id = match kind {
        Kind::Brokerage => store::office(&mut tx, SIGUNGU, number).await?,
        Kind::Business => store::business(&mut tx, number).await?,
    };
    tx.commit().await?;
    Ok(organization_id)
}

/// `member_id` in `organization_id` as `role` from now on, joined `through` what proved them.
pub async fn place(
    pool: &PgPool,
    organization_id: Uuid,
    member_id: Uuid,
    role: Role,
    through: &str,
) -> TestResult {
    sqlx::query(
        "INSERT INTO member.membership_version (organization_id, member_id, version, role, active, verified_through) \
         SELECT $1, $2, coalesce(max(version), 0) + 1, $3, true, $4 FROM member.membership_version \
         WHERE organization_id = $1 AND member_id = $2",
    )
    .bind(organization_id)
    .bind(member_id)
    .bind(role)
    .bind(through)
    .execute(pool)
    .await?;
    Ok(())
}

/// Ends `member_id`'s place in `organization_id`, as they resigned.
pub async fn end(pool: &PgPool, organization_id: Uuid, member_id: Uuid) -> TestResult {
    sqlx::query(
        "INSERT INTO member.membership_version \
                (organization_id, member_id, version, role, active, ended_reason, verified_through) \
         SELECT organization_id, member_id, version + 1, role, false, 'resigned', verified_through \
         FROM member.membership WHERE organization_id = $1 AND member_id = $2",
    )
    .bind(organization_id)
    .bind(member_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// A complete load of the roster's next file, which its rows name.
pub async fn load(pool: &PgPool) -> TestResult<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO member.real_estate_broker_lookup_load (office_snapshot_id, member_snapshot_id,
             office_watermark, member_watermark, changed_offices, inserted_rows, retired_rows, completes_load,
             office_file)
         SELECT 1, 1, day, day, 1, 1, 0, true, day
           FROM (SELECT to_char(timestamp '2099-01-01' + count(*) * interval '1 day', 'YYYY-MM-DD HH24:MI:SS') AS day
                   FROM member.real_estate_broker_lookup_load) next
         RETURNING id",
    )
    .fetch_one(pool)
    .await?)
}

/// Reads the newest file again, whole: what a load says of each office once its rows are written.
pub async fn read_again(pool: &PgPool) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.real_estate_broker_lookup_load (office_snapshot_id, member_snapshot_id, office_watermark, \
             member_watermark, changed_offices, inserted_rows, retired_rows, completes_load, office_file) \
         SELECT office_snapshot_id, member_snapshot_id, office_watermark, member_watermark, 0, 0, 0, true, office_file \
           FROM member.real_estate_broker_lookup_load ORDER BY id DESC LIMIT 1",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// The office `number` on the roster as `load` holds it, doing business as `status` says.
pub async fn roster_office(pool: &PgPool, load: i64, number: &str, status: &str) -> TestResult {
    sqlx::query(
        "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key,
             office_name, status_code, status_name, loaded_by_load_id)
         VALUES ($1, $2, replace($2, '-', ''), '합성 중개사무소', '1', $3, $4)",
    )
    .bind(SIGUNGU)
    .bind(number)
    .bind(status)
    .bind(load)
    .execute(pool)
    .await?;
    Ok(read_again(pool).await?)
}

/// `name` at the office `number` on the roster, at `position`: the row's id.
pub async fn roster_person(
    pool: &PgPool,
    load: i64,
    number: &str,
    (name, member_kind, position): (&str, &str, Option<&str>),
) -> TestResult<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO member.real_estate_broker_member (sigungu_code, registration_no, registration_key,
             member_name, name_key, member_kind_name, license_no, license_key, position_name, loaded_by_load_id)
         VALUES ($1, $2, replace($2, '-', ''), $3, $3, $4, '209999999', '209999999', $5, $6) RETURNING id",
    )
    .bind(SIGUNGU)
    .bind(number)
    .bind(name)
    .bind(member_kind)
    .bind(position)
    .bind(load)
    .fetch_one(pool)
    .await?)
}

/// A paper of `kind` that `member_id` uploaded, one page of it kept: read whole by the machine, or left to staff to paint
/// for `waits_for`.
pub async fn paper(
    pool: &PgPool,
    member_id: Uuid,
    kind: &str,
    waits_for: Option<&str>,
) -> TestResult<Uuid> {
    let document_id = unread(pool, member_id, kind).await?;
    sqlx::query(
        "INSERT INTO member.document_reading (reading_id, document_id, done_by, started_at, finished_at, pages, \
                unread_fields, unread_reason, waits_for) \
         VALUES ($1, $1, 'machine', now(), now(), 1, '{}', CASE WHEN $2 = 'unread' THEN 'no_text' END, $2)",
    )
    .bind(document_id)
    .bind(waits_for)
    .execute(pool)
    .await?;
    Ok(document_id)
}

/// A paper of `kind` that `member_id` uploaded and nothing reads.
pub async fn unread(pool: &PgPool, member_id: Uuid, kind: &str) -> TestResult<Uuid> {
    let document_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO member.document (document_id, member_id, kind, object_key, sha256, media_type, bytes, stored_at) \
         VALUES ($1, $2, $3, 'documents/' || $1, encode(sha256(convert_to($1::text, 'UTF8')), 'hex'), 'image/png', 1, now())",
    )
    .bind(document_id)
    .bind(member_id)
    .bind(kind)
    .execute(pool)
    .await?;
    Ok(document_id)
}

/// A paper of `kind` that `member_id` uploaded and the machine was to read `hours` ago, and did not yet.
pub async fn asked(pool: &PgPool, member_id: Uuid, kind: &str, hours: i32) -> TestResult<Uuid> {
    let document_id = unread(pool, member_id, kind).await?;
    sqlx::query(
        "INSERT INTO member.document_reading (reading_id, document_id, done_by, recorded_at) \
         VALUES ($1, $1, 'machine', now() - make_interval(hours => $2))",
    )
    .bind(document_id)
    .bind(hours)
    .execute(pool)
    .await?;
    Ok(document_id)
}

/// Puts the paper `document_id` on `listing_id`.
pub async fn attach(pool: &PgPool, document_id: Uuid, listing_id: Uuid) -> TestResult {
    sqlx::query("INSERT INTO member.listing_document (document_id, listing_id) VALUES ($1, $2)")
        .bind(document_id)
        .bind(listing_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// The registry found the place `was` to be `now`.
pub async fn one_place(to: impl PgExecutor<'_>, was: &str, now: &str) -> TestResult {
    sqlx::query("INSERT INTO member.place_redirect (place_id, redirect_to) VALUES ($1, $2)")
        .bind(was)
        .bind(now)
        .execute(to)
        .await?;
    Ok(())
}

/// A version of the listing `listing_id` written `days` ago, as the listing service writes one: its number, `publication`
/// and `revision`, and whose it is (its owner, and the business it is listed for).
pub async fn listing(
    to: impl PgExecutor<'_>,
    listing_id: Uuid,
    (version, publication, revision): (i32, &str, &str),
    (owner, business): (Uuid, Option<Uuid>),
    days: i32,
) -> TestResult {
    sqlx::query(
        "WITH written AS (INSERT INTO listing.listing_version (listing_id, version, publication, revision, closed_reason, \
                 organization_id, organization_kind, owner_member_id, contract, body, updated_at, recorded_at) \
             VALUES ($1, $2, $3, $4, CASE $3 WHEN 'closed' THEN 'withdrawn' END, $6, CASE WHEN $6 IS NOT NULL THEN 'business' END, \
                 $5, 'synthetic', '{\"visibility\": \"private\", \"category\": \"warehouse\", \"parcels\": [{\"place_id\": \"place-1\"}]}', \
                 now() - make_interval(days => $7), now() - make_interval(days => $7)) RETURNING *) \
         INSERT INTO listing.listing (listing_id, version, publication, revision, published_version, closed_reason, \
             organization_id, organization_kind, owner_member_id, place_id, address, filterable, body, updated_at) \
         SELECT listing_id, version, publication, revision, CASE publication WHEN 'published' THEN version END, closed_reason, \
             organization_id, organization_kind, owner_member_id, 'place-1', '가상도 가상읍 가동리 603', '{}', body, updated_at FROM written \
         ON CONFLICT (listing_id) DO UPDATE SET (version, publication, revision, published_version, closed_reason, updated_at) \
             = (excluded.version, excluded.publication, excluded.revision, excluded.published_version, excluded.closed_reason, \
                excluded.updated_at)",
    )
    .bind(listing_id)
    .bind(version)
    .bind(publication)
    .bind(revision)
    .bind(owner)
    .bind(business)
    .bind(days)
    .execute(to)
    .await?;
    Ok(())
}

/// Keeps `values` (`document::values::Values` as JSON) as what the machine read of the paper [`paper`] made.
pub async fn read(
    pool: &PgPool,
    (document_id, member_id): (Uuid, Uuid),
    values: &serde_json::Value,
) -> TestResult {
    sqlx::query("UPDATE member.document_reading SET read_values = $2 WHERE reading_id = $1")
        .bind(document_id)
        .bind(super::service::sealed(
            member_id,
            "read_values",
            document_id,
            &values.to_string(),
        ))
        .execute(pool)
        .await?;
    Ok(())
}

/// Publishes `versions` as the console does, each a draft one staff member wrote and another approved; the store
/// takes an approval of a past day (the service refuses one).
pub async fn publish(pool: &PgPool, versions: &serde_json::Value) -> TestResult {
    for version in versions.as_array().ok_or("no versions")? {
        let draft_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO member.consent_terms_draft (draft_id, revision, terms_id, kind, effective_from, body, written_by) \
             VALUES ($1, 1, $2->>'terms_id', $2->>'kind', ($2->>'effective_from')::date, $2, 'synthetic-writer')",
        )
        .bind(draft_id)
        .bind(version)
        .execute(pool)
        .await?;
        sqlx::query(
            "INSERT INTO member.consent_terms_decision (draft_id, revision, decision, decided_by) \
             VALUES ($1, 1, 'approved', 'synthetic-approver')",
        )
        .bind(draft_id)
        .execute(pool)
        .await?;
        sqlx::query(
            "INSERT INTO member.consent_terms (terms_id, kind, effective_from, body) \
             VALUES ($1->>'terms_id', $1->>'kind', ($1->>'effective_from')::date, $1)",
        )
        .bind(version)
        .execute(pool)
        .await?;
    }
    Ok(())
}

/// Third-party terms `terms_id` in force since `from`, to [`publish`].
pub fn third_party(terms_id: &str, from: &str) -> serde_json::Value {
    serde_json::json!({ "terms_id": terms_id, "kind": "third_party", "title": "합성 제3자 제공",
        "effective_from": from, "major": true, "body": "합성 전문",
        "recipients": [{ "recipient_id": "recipient-a", "name": "", "purpose": "", "items": ["이름", "연락처"], "retention": "" }],
        "refusal_right": "", "refusal_consequence": "" })
}

/// A new notice of `brokerage`'s fee, which the terms call `recipient_id`.
pub async fn fee(
    pool: &PgPool,
    version: i32,
    (brokerage, recipient_id): (Uuid, &str),
) -> TestResult {
    sqlx::query("INSERT INTO member.deal_notice (version, organization_id, recipient_id, fee_percent) VALUES ($1, $2, $3, 0.5)")
        .bind(version)
        .bind(brokerage)
        .bind(recipient_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// A listing out for sale: `organization`'s, seen by `visibility`, a `category` at `price` won.
pub async fn out(
    pool: &PgPool,
    (organization, kind): (Uuid, &str),
    visibility: &str,
    (category, price): (&str, i64),
) -> TestResult<Uuid> {
    let listing_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO listing.listing (listing_id, version, publication, revision, published_version, organization_id, \
             organization_kind, visibility, pnu, address, area_m2, filterable, body, published_at, updated_at) \
         VALUES ($1, 1, 'published', 'none', 1, $2, $3, $4, '9999910100100010000', '예시도 예시시 예시동 1', 500, \
             jsonb_build_object('category', $5::text, 'deal_type', 'sale', 'sale_price_krw', $6::bigint), \
             '{\"photos\": [\"media/listing-photo/synthetic.webp\"]}', now(), now())",
    )
    .bind(listing_id)
    .bind(organization)
    .bind(kind)
    .bind(visibility)
    .bind(category)
    .bind(price)
    .execute(pool)
    .await?;
    Ok(listing_id)
}

/// Gives `listing_id` to `owner` to answer for, in the organization `to` of that kind when it is another's now.
pub async fn pass(
    pool: &PgPool,
    listing_id: Uuid,
    to: Option<(Uuid, &str)>,
    owner: Uuid,
) -> TestResult {
    let (organization, kind) = to.unzip();
    sqlx::query(
        "WITH now AS (UPDATE listing.listing SET version = version + 1, owner_member_id = $2, \
                 organization_id = coalesce($3, organization_id), organization_kind = coalesce($4, organization_kind) \
             WHERE listing_id = $1 RETURNING *) \
         INSERT INTO listing.listing_version (listing_id, version, publication, revision, organization_id, \
             organization_kind, owner_member_id, contract, body, updated_at) \
         SELECT listing_id, version, publication, revision, organization_id, organization_kind, owner_member_id, \
             'synthetic', body, now() FROM now",
    )
    .bind(listing_id)
    .bind(owner)
    .bind(organization)
    .bind(kind)
    .execute(pool)
    .await?;
    Ok(())
}

/// The business `number`, open, the member `sub` acting for it.
pub async fn business(pool: &PgPool, number: &str, sub: &str) -> TestResult<Uuid> {
    let business = organization(pool, Kind::Business, number).await?;
    let owner = super::service::member(pool, sub, "합성 주인").await?;
    place(pool, business, owner, Role::Representative, "nts").await?;
    tax_office_says(pool, business, "open").await?;
    Ok(business)
}

/// The tax office says from now on that every workplace of `business` is `standing`.
pub async fn tax_office_says(pool: &PgPool, business: Uuid, standing: &str) -> TestResult {
    sqlx::query(
        "INSERT INTO member.workplace_standing (registration_number, standing, checked_at) \
         SELECT registration_number, $2, clock_timestamp() FROM member.workplace WHERE organization_id = $1",
    )
    .bind(business)
    .bind(standing)
    .execute(pool)
    .await?;
    Ok(())
}

/// How many the member service tells of all that is committed now. Another test's write on this server that began before
/// holds the news back until it ends.
pub async fn told_now(pool: &PgPool) -> TestResult<u64> {
    let now: String = sqlx::query_scalar("SELECT pg_current_xact_id()::text")
        .fetch_one(pool)
        .await?;
    let mut told = 0;
    for _ in 0..600 {
        told += tell_listing_news(pool).await?;
        let read: bool = sqlx::query_scalar("SELECT read_to > $1::xid8 FROM member.listing_news")
            .bind(&now)
            .fetch_one(pool)
            .await?;
        if read {
            return Ok(told);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err("a write on this server did not end within a minute".into())
}

/// What is on record of staff's looks through `route`, the first first, and not whence they asked.
pub async fn looks(pool: &PgPool, route: &str) -> sqlx::Result<Vec<serde_json::Value>> {
    sqlx::query_scalar(
        "SELECT after - 'address' FROM audit.event WHERE source = 'member' AND actor_kind = 'staff' AND after->>'route' = $1 \
         ORDER BY event_id",
    )
    .bind(route)
    .fetch_all(pool)
    .await
}
