//! The store of conversations: each one row as it stands now, and its messages beside it, numbered from one.

use catalog_domain::real_estate_broker::name_key;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use service_shell::access::StaffMember;
use sqlx::{types::Json, FromRow, PgConnection, PgPool};
use uuid::Uuid;

use super::{
    photo::ConversationPhoto,
    visit::{self, MessageVisit, VisitStep},
    ConversationAuthor, ConversationListing, ConversationRequest, ConversationWith, Reader, Side,
    State, UNSEND_HOURS,
};

/// A conversation as one of its sides has it.
#[derive(FromRow)]
#[allow(clippy::struct_excessive_bools)]
pub struct Row {
    /// Its id.
    pub conversation_id: Uuid,
    /// Whose key what staff write is sealed with.
    pub seeker_member_id: Uuid,
    /// Whom staff who read it see: who began it and, when it is staff's side that did, who lists the listing.
    pub members: Vec<Uuid>,
    /// The side of who reads.
    pub side: Side,
    /// Whether they read alone: an assistant of the office on that side.
    pub read_only: bool,
    /// The listing it is about.
    pub listing: Option<Json<ConversationListing>>,
    /// The request it is about.
    pub request: Option<Json<ConversationRequest>>,
    /// Whether the brokerage writes in it for a buyer, to who lists a listing themselves.
    pub for_a_buyer: bool,
    /// Whether what its member told staff may not be read now: they must agree again, or took their consent back.
    pub undisclosed: bool,
    /// What the other side is.
    pub other_kind: ConversationWith,
    /// What it is called.
    pub other_name: Option<String>,
    /// When who answered for it left it or gave the listing to another, since the conversation began.
    pub other_changed_at: Option<DateTime<Utc>>,
    /// Who answers for it since, when it is an office.
    pub other_changed_to: Option<Json<ConversationAuthor>>,
    /// Up to which number it read.
    pub other_read: i32,
    /// How many of its messages this side has not read.
    pub unread: i64,
    /// Whether anything may be written.
    pub state: State,
    /// Whether this side may open it again.
    pub mine_to_open: bool,
    /// Its newest message, to which its words are sealed.
    pub last_id: Option<Uuid>,
    /// By whose key.
    pub last_key: Option<Uuid>,
    /// Which side wrote it.
    pub last_side: Option<Side>,
    /// Its words, sealed.
    pub last_words: Option<Vec<u8>>,
    /// How many photos it was sent with.
    pub last_photos: i64,
    /// Whether it was taken back, and says nothing.
    pub last_unsent: bool,
    /// What it did about a visit.
    pub last_visit: Option<Json<MessageVisit>>,
    /// Whether it shows a listing.
    pub last_listing: bool,
    /// When.
    pub last_at: Option<DateTime<Utc>>,
    /// The visit agreed to that comes next, or was today: the number of the message that proposed it.
    pub visit_number: Option<i32>,
    /// When it is.
    pub visit_at: Option<DateTime<Utc>>,
    /// The message, to which the place is sealed.
    pub visit_id: Option<Uuid>,
    /// By whose key.
    pub visit_key: Option<Uuid>,
    /// The place, sealed.
    pub visit_words: Option<Vec<u8>>,
    /// Where it is in the list: the microsecond it was last stirred.
    pub place: i64,
}

/// The sides a reader `$1` is on, as `s`: a member's by `member.conversation_side`, an agent's of every conversation the
/// brokerage that takes requests now holds, or began for a buyer.
const fn sides(reader: Reader<'_>) -> &'static str {
    match reader {
        Reader::Member(_) => {
            "(SELECT conversation_id, side, read_only FROM member.conversation_side WHERE member_id = $1::uuid)"
        }
        Reader::Staff(_) => {
            "(SELECT h.conversation_id, 'holder' AS side, false AS read_only FROM member.conversation h \
              JOIN member.deal_brokerage b ON b.organization_id = h.holder_organization_id WHERE $1::text IS NOT NULL \
              UNION ALL SELECT f.conversation_id, 'seeker', false FROM member.conversation f \
              JOIN member.deal_brokerage b ON b.organization_id = f.seeker_organization_id WHERE f.for_request_id IS NOT NULL)"
        }
    }
}

/// Who of the organization `o.organization_id` answer, the one who does first: `o.answers` while they are of it, else its
/// representative who is of it longest. For an office that is never an assistant.
const ANSWERERS: &str = "SELECT m.member_id FROM member.membership_current m JOIN member.acting_member USING (member_id) \
     WHERE m.organization_id = o.organization_id \
     ORDER BY coalesce(m.member_id = o.answers AND (m.kind = 'business' OR m.role <> 'assistant'), false) DESC, \
              m.role <> 'representative', m.role <> 'broker', m.joined_at, m.member_id";

/// `member` of the office `organization` as the one the roster proved them by, as it says now, or said last; their licence
/// may be another since: a 중개보조원 becomes a 공인중개사.
fn on_the_roster(organization: &str, member: &str) -> String {
    format!(
        "(SELECT jsonb_build_object('name', now.member_name, 'division', now.member_kind_name) \
            FROM member.membership_version v JOIN member.real_estate_broker_member proven ON proven.id = v.roster_person_id \
            JOIN member.real_estate_broker_member now ON now.sigungu_code = proven.sigungu_code \
             AND now.registration_no = proven.registration_no AND now.name_key = proven.name_key \
           WHERE v.organization_id = {organization} AND v.member_id = {member} \
           ORDER BY v.version DESC, now.retired_by_load_id DESC NULLS FIRST, \
             now.license_key IS NOT DISTINCT FROM proven.license_key DESC, now.id LIMIT 1)"
    )
}

/// Whether who looks for a place in the conversation `c` may open the listing `l` now: its address is theirs to read only then.
const OPEN_TO_SEEKER: &str = "member.opens_to_seeker(c.conversation_id, l.listing_id)";

/// The columns of a [`Row`], for `reader`. The brokerage's agent, who asks for a buyer, reads an address as the holder does.
fn row(reader: Reader<'_>) -> String {
    format!(
        "SELECT c.conversation_id, c.seeker_member_id, \
            array_remove(ARRAY[c.seeker_member_id, CASE s.side WHEN 'seeker' THEN coalesce(o.member_id, o.answers) END], NULL) AS members, \
            s.side, s.read_only, \
            (SELECT CASE WHEN s.side = 'holder' OR c.for_request_id IS NOT NULL OR {OPEN_TO_SEEKER} THEN to_jsonb(l) \
                         ELSE to_jsonb(l) || jsonb_build_object('address', NULL) END \
               FROM listing.spoken_of l WHERE l.listing_id = c.listing_id) AS listing, \
            (SELECT to_jsonb(q) FROM (SELECT r.request_id, r.number, r.purpose, r.conditions FROM member.deal_request r \
                WHERE r.request_id = coalesce(c.request_id, CASE s.side WHEN 'seeker' THEN c.for_request_id END)) q) AS request, \
            c.for_request_id IS NOT NULL AS for_a_buyer, \
            EXISTS (SELECT FROM member.deal_again a WHERE a.request_id = coalesce(c.request_id, c.for_request_id)) \
                OR EXISTS (SELECT FROM member.deal_taken_back b WHERE b.request_id = coalesce(c.request_id, c.for_request_id)) \
                AS undisclosed, \
            coalesce(g.kind, 'member') AS other_kind, \
            CASE WHEN g.kind = 'brokerage' THEN g.name \
                 ELSE (SELECT a.name FROM member.alias a \
                        WHERE a.organization_id = o.organization_id OR a.member_id = o.member_id) END AS other_name, \
            h.changed_at AS other_changed_at, \
            CASE WHEN h.changed_at IS NOT NULL AND g.kind = 'brokerage' THEN {changed_to} END AS other_changed_to, \
            CASE s.side WHEN 'seeker' THEN c.holder_read ELSE c.seeker_read END AS other_read, \
            (SELECT count(*) FROM member.conversation_message m WHERE m.conversation_id = c.conversation_id AND m.side <> s.side \
                AND m.unsent_at IS NULL AND m.number > CASE s.side WHEN 'seeker' THEN c.seeker_read ELSE c.holder_read END) AS unread, \
            t.state, \
            NOT s.read_only AND CASE t.state WHEN 'blocked' THEN CASE s.side WHEN 'seeker' THEN c.blocked_by_seeker ELSE c.blocked_by_holder OR c.for_request_id IS NOT NULL END \
                         WHEN 'closed' THEN coalesce(c.closed_by = s.side, true) \
                         ELSE false END AS mine_to_open, \
            n.message_id AS last_id, coalesce(n.member_id, c.seeker_member_id) AS last_key, n.side AS last_side, \
            CASE WHEN n.unsent_at IS NULL THEN n.words END AS last_words, n.recorded_at AS last_at, \
            n.unsent_at IS NOT NULL AS last_unsent, \
            (SELECT count(*) FROM member.conversation_photo p WHERE p.message_id = n.message_id AND n.unsent_at IS NULL) AS last_photos, \
            {last_visit} AS last_visit, coalesce(n.listing_id IS NOT NULL AND n.unsent_at IS NULL, false) AS last_listing, w.number AS visit_number, w.starts_at AS visit_at, w.visit_id, w.key AS visit_key, w.words AS visit_words, \
            (extract(epoch FROM c.stirred_at) * 1000000)::bigint AS place \
         FROM {sides} s JOIN member.conversation c USING (conversation_id) \
         CROSS JOIN LATERAL (SELECT member.state_of(c.conversation_id) AS state) t \
         CROSS JOIN LATERAL (SELECT \
             CASE s.side WHEN 'seeker' THEN c.holder_organization_id ELSE c.seeker_organization_id END AS organization_id, \
             CASE WHEN s.side = 'seeker' THEN c.holder_member_id \
                  WHEN c.seeker_organization_id IS NULL THEN c.seeker_member_id END AS member_id, \
             CASE s.side WHEN 'seeker' THEN (SELECT a.member_id FROM listing.put_in_charge a \
                     WHERE a.listing_id = c.listing_id AND a.organization_id = c.holder_organization_id) \
                  ELSE c.seeker_member_id END AS answers) o \
         LEFT JOIN member.organization_standing g ON g.organization_id = o.organization_id \
         CROSS JOIN LATERAL (SELECT greatest((SELECT p.left_at FROM ( \
                SELECT coalesce(w.left_at, CASE WHEN NOT v.active THEN v.recorded_at END) AS left_at, v.role \
                  FROM member.membership_version v JOIN member.member w USING (member_id) \
                 WHERE v.organization_id = o.organization_id AND v.member_id = o.answers \
                 ORDER BY v.version DESC LIMIT 1) p \
              WHERE p.left_at > c.created_at AND (g.kind = 'business' OR p.role <> 'assistant')), \
                CASE s.side WHEN 'seeker' THEN (SELECT a.given_at FROM listing.put_in_charge a \
                    WHERE a.listing_id = c.listing_id AND a.organization_id = o.organization_id AND a.given_at > c.created_at) END) AS changed_at) h \
         LEFT JOIN LATERAL (SELECT * FROM member.conversation_message m WHERE m.conversation_id = c.conversation_id \
             ORDER BY m.number DESC LIMIT 1) n ON true \
         LEFT JOIN LATERAL (SELECT m.number, v.starts_at, v.visit_id, coalesce(m.member_id, c.seeker_member_id) AS key, m.words \
             FROM member.conversation_visit v JOIN member.conversation_message m ON m.message_id = v.visit_id \
             WHERE v.conversation_id = c.conversation_id AND v.state = 'agreed' AND v.starts_at >= date_trunc('day', now(), 'Asia/Seoul') \
             ORDER BY v.starts_at < now(), v.starts_at LIMIT 1) w ON true",
        sides = sides(reader),
        last_visit = visit::of_message("n"),
        changed_to = on_the_roster("o.organization_id", &format!("({ANSWERERS} LIMIT 1)"))
    )
}

/// Binds who reads as `$1`: a member's id or a staff id, as text either way.
pub(super) fn name(reader: Reader<'_>) -> String {
    match reader {
        Reader::Member(member_id) => member_id.to_string(),
        Reader::Staff(staff) => staff.staff_id.clone(),
    }
}

/// The conversation `conversation_id`, when `reader` is on a side of it.
///
/// # Errors
/// The store cannot be read.
pub async fn one(
    reads: &mut PgConnection,
    reader: Reader<'_>,
    conversation_id: Uuid,
) -> sqlx::Result<Option<Row>> {
    sqlx::query_as(&format!(
        "{} WHERE c.conversation_id = $2 LIMIT 1",
        row(reader)
    ))
    .bind(name(reader))
    .bind(conversation_id)
    .fetch_optional(reads)
    .await
}

/// Whether the row `listed` is of what the bound words `named` name: its other side, its listing's address or its request's
/// number, whatever the case.
fn is_named(named: &str) -> String {
    format!(
        "({named}::text IS NULL OR strpos(lower(concat_ws(' ', other_name, listing->>'address', request->>'number')), lower({named})) > 0)"
    )
}

/// `member_id`'s conversations, of all or about `listing_id`, and named `named` ([`is_named`]), after the place and id
/// `after`, last stirred first.
///
/// # Errors
/// The store cannot be read.
pub async fn of_member(
    reads: &mut PgConnection,
    member_id: Uuid,
    listing_id: Option<Uuid>,
    named: Option<&str>,
    after: Option<(i64, Uuid)>,
    most: i64,
) -> sqlx::Result<Vec<Row>> {
    let reader = Reader::Member(member_id);
    let (place, conversation_id) = after.unzip();
    sqlx::query_as(&format!(
        "SELECT * FROM ({}) listed WHERE ($2::bigint IS NULL OR (place, conversation_id) < ($2, $3)) \
         AND ($5::uuid IS NULL OR listing->>'listing_id' = $5::text) AND {} \
         ORDER BY place DESC, conversation_id DESC LIMIT $4",
        row(reader),
        is_named("$6")
    ))
    .bind(name(reader))
    .bind(place)
    .bind(conversation_id)
    .bind(most)
    .bind(listing_id)
    .bind(named)
    .fetch_all(reads)
    .await
}

/// Which conversations staff list.
#[derive(Clone, Copy, Debug, Default)]
pub struct Listed {
    /// Those with something they have not read alone.
    pub unread: bool,
    /// Those of a request this staff member has, or a listing's they answered last alone.
    pub mine: bool,
}

/// The conversations of the brokerage in which something was written, named `named`, as [`of_member`].
///
/// # Errors
/// The store cannot be read.
// shortcut: every conversation is put in order for each page, until thousands are held: then a page is found by its index first.
pub async fn of_brokerage(
    reads: &mut PgConnection,
    staff: &StaffMember,
    listed: Listed,
    named: Option<&str>,
    after: Option<(i64, Uuid)>,
    most: i64,
) -> sqlx::Result<Vec<Row>> {
    let (place, conversation_id) = after.unzip();
    sqlx::query_as(&format!(
        "SELECT * FROM ({}) listed WHERE last_id IS NOT NULL AND ($2::bigint IS NULL OR (place, conversation_id) < ($2, $3)) \
         AND (NOT $5 OR unread > 0) \
         AND (NOT $6 OR $1 = CASE WHEN request IS NULL \
             THEN (SELECT m.staff_id FROM member.conversation_message m WHERE m.conversation_id = listed.conversation_id \
                     AND m.staff_id IS NOT NULL ORDER BY m.number DESC LIMIT 1) \
             ELSE (SELECT r.assigned_to FROM member.conversation c JOIN member.deal_request r ON r.request_id = coalesce(c.request_id, c.for_request_id) \
                    WHERE c.conversation_id = listed.conversation_id) END) AND {} \
         ORDER BY place DESC, conversation_id DESC LIMIT $4",
        row(Reader::Staff(staff)),
        is_named("$7")
    ))
    .bind(&staff.staff_id)
    .bind(place)
    .bind(conversation_id)
    .bind(most)
    .bind(listed.unread)
    .bind(listed.mine)
    .bind(named)
    .fetch_all(reads)
    .await
}

/// A message as it is read.
#[derive(FromRow)]
pub struct MessageRow {
    /// Its number.
    pub number: i32,
    /// Its id, to which its words are sealed.
    pub message_id: Uuid,
    /// Which side wrote it.
    pub side: Side,
    /// Who wrote it: a member's id or a staff id, as [`name`].
    pub writer: String,
    /// The key it was written once with.
    pub idempotency_key: Uuid,
    /// Whose key its words are sealed with.
    pub key_member_id: Uuid,
    /// Its words, sealed; none when it was taken back and is shut to who reads, or says what was done to a visit.
    pub words: Option<Vec<u8>>,
    /// The photos sent with it, in order.
    pub photos: Json<Vec<ConversationPhoto>>,
    /// Whether it was taken back.
    pub unsent: bool,
    /// Whether its writer may take it back while it is new enough: not yet taken back, and no answer about a visit.
    pub unsendable: bool,
    /// What it did about a visit.
    pub visit: Option<Json<MessageVisit>>,
    /// The listing it shows.
    pub listing: Option<Json<ConversationListing>>,
    /// Whether who looks for a place may open that listing now.
    pub listing_open: bool,
    /// The message it answers.
    pub replied: Option<Json<Replied>>,
    /// That one's words, sealed; none when it was taken back.
    pub replied_words: Option<Vec<u8>>,
    /// Who in the office wrote it.
    pub author: Option<Json<ConversationAuthor>>,
    /// When.
    pub recorded_at: DateTime<Utc>,
}

/// The message another answers, without its words.
#[derive(Debug, Deserialize)]
pub struct Replied {
    /// Its number.
    pub number: i32,
    /// Its id, to which its words are sealed.
    pub message_id: Uuid,
    /// Which side wrote it.
    pub side: Side,
    /// Whose key its words are sealed with.
    pub key_member_id: Uuid,
    /// How many photos it was sent with.
    pub photos: i64,
    /// Whether it shows a listing.
    pub listing: bool,
    /// Whether it was taken back.
    pub unsent: bool,
}

/// What a side reads of a conversation: the messages not taken back.
const KEPT: &str = "m.unsent_at IS NULL";

/// The columns of a [`MessageRow`], whose words and photos are there when `open` holds of the message `m`. An agent is who
/// the message says; a member of an office is who the roster does.
fn message_row(open: &str) -> String {
    format!(
        "SELECT m.number, m.message_id, m.side, coalesce(m.member_id::text, m.staff_id) AS writer, m.idempotency_key, coalesce(m.member_id, c.seeker_member_id) AS key_member_id, \
             CASE WHEN {open} THEN m.words END AS words, m.unsent_at IS NOT NULL AS unsent, \
             m.unsent_at IS NULL AND m.visit_step IS NULL AS unsendable, \
             (SELECT coalesce(jsonb_agg(jsonb_build_object('photo_id', p.photo_id, 'width', p.width, 'height', p.height) \
                 ORDER BY p.place), '[]') FROM member.conversation_photo p WHERE p.message_id = m.message_id AND ({open})) AS photos, {visit} AS visit, \
             (SELECT to_jsonb(l) FROM listing.spoken_of l WHERE l.listing_id = m.listing_id AND ({open})) AS listing, \
             EXISTS (SELECT FROM listing.spoken_of l WHERE l.listing_id = m.listing_id AND {OPEN_TO_SEEKER}) AS listing_open, \
             CASE WHEN {open} THEN a.words END AS replied_words, CASE WHEN a.number IS NOT NULL AND ({open}) THEN jsonb_build_object( \
                 'number', a.number, 'message_id', a.message_id, 'side', a.side, 'key_member_id', coalesce(a.member_id, c.seeker_member_id), \
                 'photos', CASE WHEN a.unsent_at IS NULL THEN (SELECT count(*) FROM member.conversation_photo p WHERE p.message_id = a.message_id) ELSE 0 END, \
                 'listing', a.listing_id IS NOT NULL AND a.unsent_at IS NULL, 'unsent', a.unsent_at IS NOT NULL) END AS replied, \
             CASE WHEN m.staff_name IS NOT NULL THEN jsonb_build_object('name', m.staff_name, 'division', m.staff_division) \
                  WHEN m.side = 'holder' THEN {author} END AS author, m.recorded_at \
         FROM member.conversation_message m JOIN member.conversation c USING (conversation_id) \
         LEFT JOIN LATERAL (SELECT r.number, r.message_id, r.side, r.member_id, r.listing_id, r.unsent_at, \
                 CASE WHEN r.unsent_at IS NULL THEN r.words END AS words \
             FROM member.conversation_message r WHERE r.conversation_id = m.conversation_id AND r.number = m.reply_to) a ON true \
         WHERE m.conversation_id = $1",
        visit = visit::of_message("m"),
        author = on_the_roster("c.holder_organization_id", "m.member_id")
    )
}

/// The message `number` of `conversation_id`.
///
/// # Errors
/// The store cannot be read.
pub async fn message(
    reads: &mut PgConnection,
    conversation_id: Uuid,
    number: i32,
) -> sqlx::Result<Option<MessageRow>> {
    sqlx::query_as(&format!("{} AND m.number = $2", message_row(KEPT)))
        .bind(conversation_id)
        .bind(number)
        .fetch_optional(reads)
        .await
}

/// The messages of `conversation_id` past `after`, in order.
///
/// # Errors
/// The store cannot be read.
pub async fn messages_after(
    reads: &mut PgConnection,
    conversation_id: Uuid,
    after: i32,
    most: i64,
) -> sqlx::Result<Vec<MessageRow>> {
    sqlx::query_as(&format!(
        "{} AND m.number > $2 ORDER BY m.number LIMIT $3",
        message_row(KEPT)
    ))
    .bind(conversation_id)
    .bind(after)
    .bind(most)
    .fetch_all(reads)
    .await
}

/// The messages of `conversation_id` before `before`, or its newest, the newest first.
///
/// # Errors
/// The store cannot be read.
pub async fn messages_before(
    reads: &mut PgConnection,
    conversation_id: Uuid,
    before: Option<i32>,
    most: i64,
) -> sqlx::Result<Vec<MessageRow>> {
    sqlx::query_as(&format!(
        "{} AND ($2::integer IS NULL OR m.number < $2) ORDER BY m.number DESC LIMIT $3",
        message_row(KEPT)
    ))
    .bind(conversation_id)
    .bind(before)
    .bind(most)
    .fetch_all(reads)
    .await
}

/// The words of a message, sealed.
#[derive(Debug, sqlx::FromRow)]
pub struct SealedWords {
    /// The message's number.
    pub number: i32,
    /// Its id, to which they are sealed.
    pub message_id: Uuid,
    /// Whose key they are sealed with.
    pub key_member_id: Uuid,
    /// The words.
    pub words: Vec<u8>,
}

/// The words of the messages of `conversation_id` before `before`, or its newest, the newest first.
///
/// # Errors
/// The store cannot be read.
pub async fn words_before(
    reads: &mut PgConnection,
    conversation_id: Uuid,
    before: Option<i32>,
    most: i64,
) -> sqlx::Result<Vec<SealedWords>> {
    sqlx::query_as(&format!(
        "SELECT m.number, m.message_id, coalesce(m.member_id, c.seeker_member_id) AS key_member_id, m.words \
         FROM member.conversation_message m JOIN member.conversation c USING (conversation_id) \
         WHERE m.conversation_id = $1 AND ($2::integer IS NULL OR m.number < $2) AND m.words IS NOT NULL AND {KEPT} \
         ORDER BY m.number DESC LIMIT $3"
    ))
    .bind(conversation_id)
    .bind(before)
    .bind(most)
    .fetch_all(reads)
    .await
}

/// The messages of `conversation_id` of `numbers`, in order.
///
/// # Errors
/// The store cannot be read.
pub async fn messages_of(
    reads: &mut PgConnection,
    conversation_id: Uuid,
    numbers: &[i32],
) -> sqlx::Result<Vec<MessageRow>> {
    sqlx::query_as(&format!(
        "{} AND m.number = ANY($2) ORDER BY m.number",
        message_row(KEPT)
    ))
    .bind(conversation_id)
    .bind(numbers)
    .fetch_all(reads)
    .await
}

/// The numbers of the messages of `conversation_id` taken back, in order.
///
/// # Errors
/// The store cannot be read.
pub async fn unsent(reads: &mut PgConnection, conversation_id: Uuid) -> sqlx::Result<Vec<i32>> {
    sqlx::query_scalar(
        "SELECT number FROM member.conversation_message WHERE conversation_id = $1 AND unsent_at IS NOT NULL ORDER BY number",
    )
    .bind(conversation_id)
    .fetch_all(reads)
    .await
}

/// The message the report `report_id` is of, taken back or not, with the `around` before and after it, in order, and the
/// side of who reported it.
///
/// # Errors
/// The store cannot be read.
pub async fn reported(
    reads: &mut PgConnection,
    report_id: Uuid,
    around: i32,
) -> sqlx::Result<(Side, Vec<MessageRow>)> {
    let (conversation_id, message_id, number, side): (Uuid, Uuid, i32, Side) = sqlx::query_as(
        "SELECT conversation_id, message_id, number, side FROM member.conversation_report WHERE report_id = $1",
    )
    .bind(report_id)
    .fetch_one(&mut *reads)
    .await?;
    let rows = sqlx::query_as(&format!(
        "{} AND abs(m.number - $3) <= $4 ORDER BY m.number",
        message_row("m.unsent_at IS NULL OR m.message_id = $2")
    ))
    .bind(conversation_id)
    .bind(message_id)
    .bind(number)
    .bind(around)
    .fetch_all(reads)
    .await?;
    Ok((side, rows))
}

/// Takes back the message `number` that `writer` wrote in `conversation_id`: whether it is, for one older than [`UNSEND_HOURS`] stays,
/// and none when they wrote no such one.
///
/// # Errors
/// The store cannot be written.
pub async fn unsend(
    tx: &mut PgConnection,
    writer: Reader<'_>,
    conversation_id: Uuid,
    number: i32,
) -> sqlx::Result<Option<bool>> {
    let (member_id, staff_id) = apart(writer);
    sqlx::query_scalar(
        "UPDATE member.conversation_message SET unsent_at = CASE WHEN recorded_at > now() - make_interval(hours => $5) \
             THEN coalesce(unsent_at, now()) ELSE unsent_at END \
         WHERE conversation_id = $1 AND number = $2 AND member_id IS NOT DISTINCT FROM $3 AND staff_id IS NOT DISTINCT FROM $4 \
           AND visit_step IS NULL RETURNING unsent_at IS NOT NULL",
    )
    .bind(conversation_id)
    .bind(number)
    .bind(member_id)
    .bind(staff_id)
    .bind(UNSEND_HOURS)
    .fetch_optional(tx)
    .await
}

/// Holds `conversation_id` until the transaction ends.
///
/// # Errors
/// The store cannot be read.
pub async fn hold(tx: &mut PgConnection, conversation_id: Uuid) -> sqlx::Result<()> {
    sqlx::query("SELECT FROM member.conversation WHERE conversation_id = $1 FOR UPDATE")
        .bind(conversation_id)
        .execute(tx)
        .await?;
    Ok(())
}

/// Words sealed for a message to be.
pub struct Sealed {
    /// The message.
    pub message_id: Uuid,
    /// Sealed.
    pub words: Vec<u8>,
}

/// A message to be added.
#[derive(Clone, Copy)]
pub struct Said<'a> {
    /// Its id.
    pub message_id: Uuid,
    /// Its words, sealed.
    pub words: Option<&'a [u8]>,
    /// Or what it does to a visit.
    pub step: Option<(Uuid, VisitStep)>,
    /// The listing it shows.
    pub listing_id: Option<Uuid>,
    /// The number of the message it answers.
    pub reply_to: Option<i32>,
    /// The key it is written once with.
    pub idempotency_key: Uuid,
}

/// The number of the message `writer` wrote with `idempotency_key`, if they did.
///
/// # Errors
/// The store cannot be read.
pub async fn written(
    reads: &mut PgConnection,
    conversation_id: Uuid,
    writer: Reader<'_>,
    idempotency_key: Uuid,
) -> sqlx::Result<Option<i32>> {
    let (member_id, staff_id) = apart(writer);
    sqlx::query_scalar(
        "SELECT number FROM member.conversation_message WHERE conversation_id = $1 AND idempotency_key = $2 \
         AND member_id IS NOT DISTINCT FROM $3 AND staff_id IS NOT DISTINCT FROM $4",
    )
    .bind(conversation_id)
    .bind(idempotency_key)
    .bind(member_id)
    .bind(staff_id)
    .fetch_optional(reads)
    .await
}

/// Who wrote, as the two columns that say it.
pub(super) const fn apart(writer: Reader<'_>) -> (Option<Uuid>, Option<&str>) {
    match writer {
        Reader::Member(member_id) => (Some(member_id), None),
        Reader::Staff(staff) => (None, Some(staff.staff_id.as_str())),
    }
}

/// Whether the side `row` is read by may show the other `listing_id`: it holds the conversation, which is about a listing of
/// its own, and the other may open that one too now.
///
/// # Errors
/// The store cannot be read.
pub async fn may_show(reads: &mut PgConnection, row: &Row, listing_id: Uuid) -> sqlx::Result<bool> {
    if row.side != Side::Holder {
        return Ok(false);
    }
    let sides: Option<(Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT seeker_member_id, coalesce(holder_organization_id, holder_member_id) FROM member.conversation \
         WHERE conversation_id = $1 AND listing_id IS NOT NULL AND for_request_id IS NULL",
    )
    .bind(row.conversation_id)
    .fetch_optional(&mut *reads)
    .await?;
    let Some((seeker, holder @ Some(_))) = sides else {
        return Ok(false);
    };
    let contact = contact(reads, seeker, listing_id).await?;
    Ok(contact.is_some_and(|of| of.holder_organization_id.or(of.holder_member_id) == holder))
}

/// Whether the message `number` of `conversation_id` may be answered: it says something still.
///
/// # Errors
/// The store cannot be read.
pub async fn may_answer(
    reads: &mut PgConnection,
    conversation_id: Uuid,
    number: i32,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.conversation_message \
             WHERE conversation_id = $1 AND number = $2 AND unsent_at IS NULL AND visit_step IS NULL)",
    )
    .bind(conversation_id)
    .bind(number)
    .fetch_one(reads)
    .await
}

/// Adds `said` to the conversation `row`, held: its number.
///
/// An agent's keeps their name, and the 구분 the roster has now of the people so named at the brokerage: none when it holds
/// no one or they differ, for a name alone does not say which of them wrote.
///
/// # Errors
/// The store cannot be written.
pub async fn add(
    tx: &mut PgConnection,
    row: &Row,
    writer: Reader<'_>,
    said: &Said<'_>,
) -> sqlx::Result<i32> {
    let (member_id, staff_id) = apart(writer);
    let (visit_id, step) = said.step.unzip();
    let staff_name = match writer {
        Reader::Member(_) => None,
        Reader::Staff(staff) => staff.staff_name.as_deref().map(str::trim),
    }
    .filter(|name| !name.is_empty());
    sqlx::query_scalar(
        "WITH stirred AS (UPDATE member.conversation SET last_number = last_number + 1, stirred_at = now() \
             WHERE conversation_id = $1 \
             RETURNING last_number, CASE $3 WHEN 'seeker' THEN seeker_organization_id ELSE holder_organization_id END AS office) \
         INSERT INTO member.conversation_message \
             (conversation_id, number, message_id, side, member_id, staff_id, words, idempotency_key, staff_name, visit_id, visit_step, listing_id, reply_to, staff_division) \
         SELECT $1, last_number, $2, $3, $4, $5, $6, $7, $8, $10, $11, $12, $13, \
             (SELECT CASE WHEN count(DISTINCT coalesce(p.member_kind_name, '')) = 1 THEN min(p.member_kind_name) END \
                FROM member.organization o JOIN member.real_estate_broker_member p \
                  ON p.sigungu_code = o.sigungu_code AND p.registration_no = o.registration_number \
               WHERE o.organization_id = office AND p.retired_by_load_id IS NULL AND replace(p.name_key, ' ', '') = $9) \
         FROM stirred RETURNING number",
    )
    .bind(row.conversation_id)
    .bind(said.message_id)
    .bind(row.side)
    .bind(member_id)
    .bind(staff_id)
    .bind(said.words)
    .bind(said.idempotency_key)
    .bind(staff_name)
    .bind(staff_name.and_then(name_key))
    .bind(visit_id)
    .bind(step)
    .bind(said.listing_id)
    .bind(said.reply_to)
    .fetch_one(tx)
    .await
}

/// Whom the side across from `side` (SQL) of the conversation `c` hears by, as `whom.member_id`.
///
/// That is a person, or of an office or a business the one who answers for it: who listed the listing, or began the
/// conversation, while they are of it, and else its representative who is of it longest. For an office that is never an
/// assistant. Of a request, and of what they wrote for a buyer, the whole brokerage hears, as of the rest that happens to
/// one.
pub(super) fn across(side: &str) -> String {
    format!(
        "CROSS JOIN LATERAL ( \
             SELECT CASE {side} WHEN 'seeker' THEN c.holder_organization_id ELSE c.seeker_organization_id END AS organization_id, \
                    CASE {side} WHEN 'seeker' THEN c.holder_member_id ELSE c.seeker_member_id END AS member_id, \
                    CASE {side} WHEN 'seeker' THEN (SELECT a.member_id FROM listing.put_in_charge a \
                                WHERE a.listing_id = c.listing_id AND a.organization_id = c.holder_organization_id) \
                            ELSE c.seeker_member_id END AS answers) o \
         CROSS JOIN LATERAL ( \
             SELECT o.member_id WHERE o.organization_id IS NULL \
             UNION ALL ({ANSWERERS} \
                 LIMIT CASE WHEN c.request_id IS NULL AND (c.for_request_id IS NULL OR {side} = 'seeker') THEN 1 END)) whom"
    )
}

/// Tells the side across from who `row` is read by ([`across`]) that something was written, once while they have not read
/// it.
///
/// # Errors
/// The store cannot be written.
pub async fn tell_other_side(tx: &mut PgConnection, row: &Row) -> sqlx::Result<()> {
    sqlx::query(&format!(
        "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
         SELECT gen_random_uuid(), whom.member_id, 'conversation_message', 'conversation', $1::text \
         FROM member.conversation c {across} \
         WHERE c.conversation_id = $1 AND NOT EXISTS (SELECT FROM member.notification n WHERE n.member_id = whom.member_id \
             AND n.kind = 'conversation_message' AND n.target_id = $1::text AND n.read_at IS NULL)",
        across = across("$2")
    ))
    .bind(row.conversation_id)
    .bind(row.side)
    .execute(tx)
    .await?;
    Ok(())
}

/// Marks the conversation of `row` read up to `number` by its reader's side, and for a member its notifications too. One
/// who only reads leaves the side's mark: who may answer still finds the message unread.
///
/// # Errors
/// The store cannot be written.
pub async fn read_up_to(
    tx: &mut PgConnection,
    row: &Row,
    reader: Reader<'_>,
    number: i32,
) -> sqlx::Result<()> {
    let column = match row.side {
        Side::Seeker => "seeker_read",
        Side::Holder => "holder_read",
    };
    if !row.read_only {
        sqlx::query(&format!(
            "UPDATE member.conversation SET {column} = least($2, last_number) WHERE conversation_id = $1 AND {column} < $2"
        ))
        .bind(row.conversation_id)
        .bind(number)
        .execute(&mut *tx)
        .await?;
    }
    if let Reader::Member(member_id) = reader {
        sqlx::query(
            "UPDATE member.notification SET read_at = now() WHERE member_id = $1 AND target_kind = 'conversation' \
             AND target_id = $2::text AND read_at IS NULL",
        )
        .bind(member_id)
        .bind(row.conversation_id)
        .execute(tx)
        .await?;
    }
    Ok(())
}

/// What a side does to a conversation as a whole.
#[derive(Clone, Copy, Debug)]
pub enum Move {
    /// Nothing more is written until they open it again.
    Close,
    /// Opens what they closed, or what closed by itself.
    Reopen,
    /// The other side writes nothing until they take it back.
    Block,
    /// Takes it back.
    Unblock,
}

/// Does `what` to the conversation of `row`, held, for its reader's side.
///
/// # Errors
/// The store cannot be written.
pub async fn alter(tx: &mut PgConnection, row: &Row, what: Move) -> sqlx::Result<()> {
    let blocked = match row.side {
        Side::Seeker => "blocked_by_seeker",
        Side::Holder => "blocked_by_holder",
    };
    let change = match what {
        // One closed by the other side stays theirs to open.
        Move::Close => "closed_by = coalesce(closed_by, $2)".to_owned(),
        Move::Reopen => "closed_by = NULL, stirred_at = now()".to_owned(),
        Move::Block => format!("{blocked} = true"),
        Move::Unblock => format!("{blocked} = false"),
    };
    let only = match what {
        Move::Reopen => "coalesce(closed_by = $2, true)",
        _ => "$2::text IS NOT NULL",
    };
    sqlx::query(&format!(
        "UPDATE member.conversation SET {change} WHERE conversation_id = $1 AND {only}"
    ))
    .bind(row.conversation_id)
    .bind(row.side)
    .execute(tx)
    .await?;
    Ok(())
}

/// Whom a member may write to about a listing.
#[derive(Clone, Copy, Debug, FromRow)]
pub struct Contact {
    /// The office or the business it is of.
    pub holder_organization_id: Option<Uuid>,
    /// Its owner, when it is of neither.
    pub holder_member_id: Option<Uuid>,
    /// Whether the member is one of them.
    pub own: bool,
    /// Whether the member is of an office, which begins no conversation.
    pub broker: bool,
}

/// Whom `member_id` may write to about `listing_id`, when they may open it now.
///
/// # Errors
/// The store cannot be read.
pub async fn contact(
    reads: &mut PgConnection,
    member_id: Uuid,
    listing_id: Uuid,
) -> sqlx::Result<Option<Contact>> {
    sqlx::query_as(
        "SELECT l.holder_organization_id, l.holder_member_id, \
                l.holder_member_id IS NOT DISTINCT FROM $1 OR EXISTS (SELECT FROM member.membership_current m \
                    WHERE m.member_id = $1 AND m.organization_id = l.holder_organization_id) AS own, \
                EXISTS (SELECT FROM member.membership_current m WHERE m.member_id = $1 AND m.kind = 'brokerage') AS broker \
         FROM listing.contactable l WHERE l.listing_id = $2 AND l.member_id = $1",
    )
    .bind(member_id)
    .bind(listing_id)
    .fetch_optional(reads)
    .await
}

/// The conversation `member_id`'s side began about `listing_id` with who has it now (`contact`).
///
/// One with who had it before is another. The last begun, when they may not open it now. A side is a member's business,
/// or their own.
///
/// # Errors
/// The store cannot be read.
pub async fn begun(
    reads: &mut PgConnection,
    member_id: Uuid,
    listing_id: Uuid,
    contact: Option<&Contact>,
) -> sqlx::Result<Option<Uuid>> {
    let business = super::alias::business_of(reads, member_id).await?;
    sqlx::query_scalar(
        "SELECT conversation_id FROM member.conversation \
         WHERE listing_id = $1 AND for_request_id IS NULL AND coalesce(seeker_organization_id, seeker_member_id) = $2 \
           AND ($3::uuid IS NULL OR coalesce(holder_organization_id, holder_member_id) = $3) ORDER BY created_at DESC LIMIT 1",
    )
    .bind(listing_id)
    .bind(business.unwrap_or(member_id))
    .bind(contact.and_then(|contact| contact.holder_organization_id.or(contact.holder_member_id)))
    .fetch_optional(reads)
    .await
}

/// How many conversations `member_id` began today.
///
/// # Errors
/// The store cannot be read.
pub async fn begun_today(reads: &mut PgConnection, member_id: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT count(*) FROM member.conversation WHERE seeker_member_id = $1 AND listing_id IS NOT NULL AND for_request_id IS NULL \
         AND created_at >= date_trunc('day', now(), 'Asia/Seoul')",
    )
    .bind(member_id)
    .fetch_one(reads)
    .await
}

/// Begins `member_id`'s conversation about `listing_id` with `contact`, for their business when they are of one; nothing when
/// another of it just did.
///
/// # Errors
/// The store cannot be written.
pub async fn begin(
    tx: &mut PgConnection,
    member_id: Uuid,
    listing_id: Uuid,
    contact: &Contact,
) -> sqlx::Result<()> {
    let business = super::alias::business_of(tx, member_id).await?;
    sqlx::query(
        "INSERT INTO member.conversation \
             (conversation_id, listing_id, seeker_member_id, seeker_organization_id, holder_organization_id, holder_member_id) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(listing_id)
    .bind(member_id)
    .bind(business)
    .bind(contact.holder_organization_id)
    .bind(contact.holder_member_id)
    .execute(&mut *tx)
    .await?;
    super::alias::give(tx, business.is_none().then_some(member_id), business).await?;
    super::alias::give(tx, contact.holder_member_id, contact.holder_organization_id).await
}

/// Opens the conversation of `member_id`'s new request `request_id` with the brokerage that takes it.
///
/// # Errors
/// The store cannot be written.
pub async fn begin_for_request(
    tx: &mut PgConnection,
    member_id: Uuid,
    request_id: Uuid,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.conversation (conversation_id, request_id, seeker_member_id, holder_organization_id) \
         SELECT $1, r.request_id, r.member_id, n.organization_id \
         FROM member.deal_request r JOIN member.deal_notice n ON n.version = r.notice_version WHERE r.request_id = $2",
    )
    .bind(Uuid::now_v7())
    .bind(request_id)
    .execute(&mut *tx)
    .await?;
    super::alias::give(tx, Some(member_id), None).await
}

/// The conversation the brokerage has with who lists `listing_id`, for the buyer whose request `request_id` is; begun when
/// there is none.
///
/// # Errors
/// The store cannot be written.
pub async fn begin_for_buyer(
    tx: &mut PgConnection,
    request_id: Uuid,
    listing_id: Uuid,
) -> sqlx::Result<Uuid> {
    let owners: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO member.conversation (conversation_id, listing_id, for_request_id, seeker_member_id, \
             seeker_organization_id, holder_organization_id) \
         SELECT $1, l.listing_id, r.request_id, r.member_id, b.organization_id, l.organization_id \
         FROM member.deal_request r CROSS JOIN member.deal_brokerage b CROSS JOIN listing.listing_of l \
         WHERE r.request_id = $2 AND l.listing_id = $3 ON CONFLICT DO NOTHING RETURNING holder_organization_id",
    )
    .bind(Uuid::now_v7())
    .bind(request_id)
    .bind(listing_id)
    .fetch_optional(&mut *tx)
    .await?;
    super::alias::give(tx, None, owners).await?;
    sqlx::query_scalar(
        "SELECT conversation_id FROM member.conversation WHERE for_request_id = $1 AND listing_id = $2",
    )
    .bind(request_id)
    .bind(listing_id)
    .fetch_one(tx)
    .await
}

/// Gives the conversations of `request_id` to the brokerage its member agreed to anew.
///
/// # Errors
/// The store cannot be written.
pub async fn hand_over(tx: &mut PgConnection, request_id: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE member.conversation c SET \
             holder_organization_id = CASE WHEN c.request_id IS NULL THEN c.holder_organization_id ELSE n.organization_id END, \
             seeker_organization_id = CASE WHEN c.request_id IS NULL THEN n.organization_id END \
         FROM member.deal_request r JOIN member.deal_notice n ON n.version = r.notice_version \
         WHERE r.request_id = $1 AND r.request_id IN (c.request_id, c.for_request_id)",
    )
    .bind(request_id)
    .execute(tx)
    .await?;
    Ok(())
}

/// How much waits for `member_id` where they are in touch with someone: the messages they have not read and may answer, and
/// the listings their agent sent them since they looked.
///
/// # Errors
/// The store cannot be read.
pub async fn waiting(pool: &PgPool, member_id: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM member.conversation_side s JOIN member.conversation c USING (conversation_id) \
                 JOIN member.conversation_message m ON m.conversation_id = c.conversation_id AND m.side <> s.side \
                  AND m.unsent_at IS NULL AND m.number > CASE s.side WHEN 'seeker' THEN c.seeker_read ELSE c.holder_read END \
                 WHERE s.member_id = $1 AND NOT s.read_only) \
              + (SELECT count(*) FROM member.deal_request r JOIN member.deal_offer o USING (request_id) \
                 JOIN listing.offer f ON f.listing_id = o.listing_id \
                 WHERE r.member_id = $1 AND r.status <> 'ended' AND o.sent AND o.seen_at IS NULL)",
    )
    .bind(member_id)
    .fetch_one(pool)
    .await
}
