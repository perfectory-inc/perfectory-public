//! What staff see of papers, read from the tables each kind is kept in.

use std::collections::BTreeMap;

use futures_util::{stream, StreamExt as _};
use serde::Deserialize;
use serde_json::json;
use service_shell::PageQuery;
use sqlx::{types::Json, PgPool};
use uuid::Uuid;

use super::{
    http::{
        FieldRead, KindCount, PageRegion, ReadingRow, Show, StaffDocumentFilter, StaffDocumentRow,
    },
    Field, Kind,
};
use crate::{papers::newest, vault::Vault};

/// How many members' names are opened at once.
const NAMES_AT_ONCE: usize = 10;

/// Every paper of the members who have not left, as `stated`: what was read of it, by the service's one reading, and
/// how its painting stands, by the newest. `attention` is the one rule of what staff are to look at.
fn stated() -> String {
    format!(
        "WITH paper AS ( \
             SELECT c.certificate_id AS document_id, 'business_certificate'::text AS kind, c.member_id, c.object_key, \
                    c.recorded_at, CASE WHEN c.evidence <> '[]' THEN c.evidence ELSE \
                        (SELECT coalesce(jsonb_agg(v), '[]') FROM ( \
                             VALUES ('business_no', c.business_no), ('trade_name', c.trade_name), \
                                    ('start_date', c.start_date::text), ('address', c.address) \
                             UNION ALL SELECT 'sectors', unnest(c.sectors) \
                             UNION ALL SELECT 'items', unnest(c.items)) v (field, text) \
                         WHERE v.text IS NOT NULL) END AS evidence, \
                    CASE c.unread_reason WHEN 'no_text' THEN 'no_text' END AS reason, \
                    array_remove(ARRAY[CASE WHEN c.business_no IS NULL THEN 'registration_number' END, \
                                       CASE WHEN c.trade_name IS NULL THEN 'trade_name' END, \
                                       CASE WHEN c.start_date IS NULL THEN 'opened_on' END, \
                                       CASE WHEN c.address IS NULL THEN 'address' END], NULL) AS unread_fields, \
                    ARRAY(SELECT b.claim_id FROM member.business_claim b \
                          WHERE b.certificate_id = c.certificate_id ORDER BY 1) AS claim_ids, \
                    ARRAY[]::uuid[] AS listing_ids, k.pages, k.waits_for \
             FROM member.business_certificate c {certificate} \
             UNION ALL \
             SELECT d.document_id, CASE WHEN d.document_type IN ('title_deed', 'power_of_attorney', 'seal_certificate') \
                                        THEN d.document_type ELSE 'other' END, d.member_id, d.object_key, \
                    d.recorded_at, coalesce(r.evidence, '[]'), r.unread_reason, \
                    CASE d.document_type \
                        WHEN 'title_deed' THEN array_remove(ARRAY[ \
                            CASE WHEN r.address IS NULL THEN 'address' END, \
                            CASE WHEN coalesce(cardinality(r.owner_hashes), 0) = 0 THEN 'owner' END], NULL) \
                        WHEN 'seal_certificate' THEN ARRAY['name', 'issued_on'] ELSE ARRAY[]::text[] END, \
                    ARRAY(SELECT b.claim_id FROM member.business_claim b \
                          WHERE d.document_id IN (b.power_of_attorney, b.seal_certificate) ORDER BY 1), \
                    ARRAY(SELECT l.listing_id FROM member.listing_document l \
                          WHERE l.document_id = d.document_id ORDER BY 1), k.pages, k.waits_for \
             FROM member.broker_document d LEFT JOIN member.title_deed_reading r USING (document_id) {document} \
         ), seen AS ( \
             SELECT p.*, v.contact_id, f.masking_id AS reading_id, f.masked_at AS read_at, f.numbers, \
                    CASE WHEN p.pages IS NULL THEN 'running' WHEN p.waits_for IS NOT NULL THEN 'waiting' \
                         ELSE 'done' END AS masking, \
                    f.masking_id IS NULL AND p.kind <> 'business_certificate' AS unread, \
                    CASE WHEN f.masking_id IS NULL AND p.kind <> 'business_certificate' THEN \
                             CASE WHEN p.recorded_at < now() - interval '1 hour' THEN 'no_answer' END \
                         WHEN f.pages = 0 THEN 'not_opened' WHEN p.reason IS NOT NULL THEN p.reason \
                         WHEN f.waits_for = 'unread' THEN 'refused' END AS failed \
             FROM paper p JOIN member.member_current v ON v.member_id = p.member_id AND v.left_at IS NULL \
             LEFT JOIN member.paper_masking f \
                 ON coalesce(f.document_id, f.certificate_id) = p.document_id AND f.staff_subject IS NULL \
         ), told AS ( \
             SELECT *, CASE WHEN failed IS NOT NULL THEN 'failed' WHEN unread THEN 'waiting' \
                            WHEN cardinality(unread_fields) > 0 OR kind = 'power_of_attorney' THEN 'partly_read' \
                            ELSE 'read' END AS state FROM seen \
         ), stated AS ( \
             SELECT *, state IN ('failed', 'partly_read') OR masking = 'waiting' AS attention, \
                    jsonb_build_object('document_id', document_id, 'kind', kind, 'recorded_at', recorded_at, \
                        'member_id', member_id, 'state', state, 'reason', failed, 'unread_fields', \
                        CASE state WHEN 'partly_read' THEN unread_fields ELSE ARRAY[]::text[] END, \
                        'masking', masking, 'masking_waits_for', waits_for, \
                        'claim_ids', claim_ids, 'listing_ids', listing_ids) AS shown \
             FROM told) ",
        certificate = newest("certificate_id", "c.certificate_id"),
        document = newest("document_id", "d.document_id"),
    )
}

/// The sealed name of the member a row names.
const NAME: &str =
    "(SELECT c.name FROM member.contact_current c WHERE c.contact_id = s.contact_id)";

/// A row, its member's contact and their sealed name.
type Listed = (Json<StaffDocumentRow>, Option<Uuid>, Option<Vec<u8>>);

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
        "{} SELECT s.shown, s.contact_id, {NAME} FROM ( \
             SELECT * FROM stated WHERE ($1 OR attention) AND ($2::jsonb IS NULL OR to_jsonb(kind) = $2) \
             AND ($3::jsonb IS NULL OR to_jsonb(state) = $3) AND ($4::uuid IS NULL OR $4 = ANY (claim_ids)) \
             AND ($5::uuid IS NULL OR $5 = ANY (listing_ids)) \
             AND ($6::date IS NULL OR recorded_at >= $6::date::timestamp AT TIME ZONE 'Asia/Seoul') \
             AND ($7::date IS NULL OR recorded_at < ($7::date + 1)::timestamp AT TIME ZONE 'Asia/Seoul') \
             AND ($8::uuid IS NULL OR document_id < $8) ORDER BY document_id DESC LIMIT $9) s \
         ORDER BY s.document_id DESC",
        stated()
    ))
    .bind(every)
    .bind(filter.kind.map(|kind| json!(kind)))
    .bind(filter.state.map(|state| json!(state)))
    .bind(filter.claim_id)
    .bind(filter.listing_id)
    .bind(filter.from)
    .bind(filter.to)
    .bind(after)
    .bind(page.read())
    .fetch_all(pool)
    .await?;
    Ok(named(vault, rows).await)
}

/// `rows` with their members' names, each opened once. One that does not open leaves its name out, never the list.
async fn named(vault: &dyn Vault, rows: Vec<Listed>) -> Vec<StaffDocumentRow> {
    let sealed: BTreeMap<Uuid, (Uuid, Vec<u8>)> = rows
        .iter()
        .filter_map(|(row, contact_id, name)| {
            Some(((*contact_id)?, (row.member_id, name.clone()?)))
        })
        .collect();
    // Gathered first: a stream of a closure over borrowed names is not `Send` to the compiler.
    let opening: Vec<_> = sealed
        .into_iter()
        .map(|(contact_id, (member_id, name))| async move {
            let opened = vault.open(member_id, "name", contact_id, &name).await;
            if let Err(error) = &opened {
                tracing::warn!(%member_id, error = format!("{error:#}"), "a member's name was not opened");
            }
            Some((member_id, opened.ok()?))
        })
        .collect();
    let opened: Vec<Option<(Uuid, String)>> = stream::iter(opening)
        .buffer_unordered(NAMES_AT_ONCE)
        .collect()
        .await;
    let names: BTreeMap<Uuid, String> = opened.into_iter().flatten().collect();
    rows.into_iter()
        .map(|(Json(row), ..)| StaffDocumentRow {
            member_name: names.get(&row.member_id).cloned(),
            ..row
        })
        .collect()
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

/// One value where it was read, as a reading keeps it; a certificate read before places were kept has none.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Traced {
    field: String,
    text: Option<String>,
    confidence: Option<f32>,
    page: Option<u16>,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

/// One paper, and what opens it.
pub struct Opened {
    /// Its row.
    pub row: StaffDocumentRow,
    /// Its name in the store.
    pub object: String,
    /// Its pages and whether they wait for staff to paint them; none while it was not read.
    pub masking: Option<(i16, bool)>,
    /// The kind's fields.
    pub fields: Vec<FieldRead>,
    /// The service's one reading of it.
    pub history: Vec<ReadingRow>,
}

/// A paper's row, its member's contact and their sealed name, its name in the store, its pages, what was read of it,
/// when and by which reading, and the first digits of its numbers, sealed.
type Kept = (
    Json<StaffDocumentRow>,
    Option<Uuid>,
    Option<Vec<u8>>,
    String,
    Option<i16>,
    Json<Vec<Traced>>,
    Option<Uuid>,
    Option<chrono::DateTime<chrono::Utc>>,
    Option<Vec<u8>>,
);

/// The paper `document_id`, or none: no such one, or its member left.
///
/// # Errors
/// The store cannot be read.
pub async fn one(
    pool: &PgPool,
    vault: &dyn Vault,
    document_id: Uuid,
) -> anyhow::Result<Option<Opened>> {
    let kept: Option<Kept> = sqlx::query_as(&format!(
        "{} SELECT s.shown, s.contact_id, {NAME}, s.object_key, s.pages, s.evidence, s.reading_id, s.read_at, s.numbers \
         FROM stated s WHERE s.document_id = $1",
        stated()
    ))
    .bind(document_id)
    .fetch_optional(pool)
    .await?;
    let Some((row, contact, name, object, pages, evidence, reading, read_at, numbers)) = kept
    else {
        return Ok(None);
    };
    let Some(row) = named(vault, vec![(row, contact, name)]).await.pop() else {
        return Ok(None);
    };
    let fronts = match numbers {
        Some(sealed) if row.kind == Kind::SealCertificate => {
            vault
                .open(row.member_id, "paper_numbers", document_id, &sealed)
                .await?
        }
        _ => String::new(),
    };
    let history = reading
        .zip(read_at)
        .map(|(reading_id, recorded_at)| ReadingRow {
            reading_id,
            recorded_at,
            state: row.state,
            reason: row.reason,
            made_by_staff_id: None,
        });
    Ok(Some(Opened {
        masking: pages.map(|pages| (pages, row.masking_waits_for.is_some())),
        fields: fields(row.kind, &evidence, &fronts),
        history: history.into_iter().collect(),
        object,
        row,
    }))
}

/// The fields a kind is read for.
const fn fields_of(kind: Kind) -> &'static [Field] {
    match kind {
        Kind::BusinessCertificate => &[
            Field::RegistrationNumber,
            Field::TradeName,
            Field::OpenedOn,
            Field::Address,
            Field::Sector,
            Field::Item,
            Field::CorporateRegistrationNumber,
        ],
        Kind::TitleDeed => &[
            Field::Address,
            Field::Owner,
            Field::CorporateRegistrationNumber,
        ],
        Kind::PowerOfAttorney => &[
            Field::Principal,
            Field::Agent,
            Field::Address,
            Field::WrittenOn,
        ],
        Kind::SealCertificate => &[Field::Name, Field::IssuedOn, Field::ResidentNumberFront],
        Kind::Other => &[],
    }
}

/// What `one` says: an owner is told apart from their number, which is kept in their stead (a person's name is not).
fn says(one: &Traced) -> [Option<(Field, Option<&str>)>; 2] {
    let text = one.text.as_deref();
    let field = match one.field.as_str() {
        "business_no" => Field::RegistrationNumber,
        "trade_name" => Field::TradeName,
        "start_date" => Field::OpenedOn,
        "address" => Field::Address,
        "sectors" => Field::Sector,
        "items" => Field::Item,
        "corp_no" => Field::CorporateRegistrationNumber,
        "owner" => {
            return [
                Some((Field::Owner, None)),
                text.map(|number| (Field::CorporateRegistrationNumber, Some(number))),
            ]
        }
        _ => return [None, None],
    };
    [Some((field, text)), None]
}

/// A line for each value of each field `kind` is read for, or for the field when it was not read.
fn fields(kind: Kind, evidence: &[Traced], fronts: &str) -> Vec<FieldRead> {
    let mut read: Vec<FieldRead> = evidence
        .iter()
        .flat_map(|one| {
            says(one)
                .into_iter()
                .flatten()
                .map(|(field, text)| FieldRead {
                    field,
                    read: true,
                    text: text.map(str::to_owned),
                    confidence: one.confidence,
                    region: one.page.map(|page| PageRegion {
                        page,
                        left: one.left,
                        top: one.top,
                        width: one.width,
                        height: one.height,
                    }),
                    compared: Vec::new(),
                })
        })
        .collect();
    let bare = |field, text: Option<&str>| FieldRead {
        field,
        read: text.is_some(),
        text: text.map(str::to_owned),
        confidence: None,
        region: None,
        compared: Vec::new(),
    };
    read.extend(
        fronts
            .split(',')
            .filter(|front| !front.is_empty())
            .map(|front| bare(Field::ResidentNumberFront, Some(front))),
    );
    for field in fields_of(kind) {
        if !read.iter().any(|one| one.field == *field) {
            read.push(bare(*field, None));
        }
    }
    let place = |field| fields_of(kind).iter().position(|known| *known == field);
    read.sort_by_key(|one| place(one.field));
    read
}

#[cfg(test)]
mod tests {
    use super::{fields, Field, Kind, Traced};

    fn read(field: &str, text: Option<&str>) -> Traced {
        Traced {
            field: field.to_owned(),
            text: text.map(str::to_owned),
            ..Traced::default()
        }
    }

    fn told(kind: Kind, evidence: &[Traced], fronts: &str) -> Vec<(Field, bool, Option<String>)> {
        fields(kind, evidence, fronts)
            .into_iter()
            .map(|one| (one.field, one.read, one.text))
            .collect()
    }

    #[test]
    fn every_field_of_a_kind_has_a_line_read_or_not() {
        let evidence = [
            read("business_no", Some("9999900001")),
            read("sectors", Some("제조업")),
            read("items", Some("기계")),
            read("sectors", Some("도매업")),
        ];
        let text = |text: &str| Some(text.to_owned());
        assert_eq!(
            told(Kind::BusinessCertificate, &evidence, ""),
            [
                (Field::RegistrationNumber, true, text("9999900001")),
                (Field::TradeName, false, None),
                (Field::OpenedOn, false, None),
                (Field::Address, false, None),
                (Field::Sector, true, text("제조업")),
                (Field::Sector, true, text("도매업")),
                (Field::Item, true, text("기계")),
                (Field::CorporateRegistrationNumber, false, None),
            ]
        );
        assert_eq!(
            told(Kind::SealCertificate, &[], "7001011"),
            [
                (Field::Name, false, None),
                (Field::IssuedOn, false, None),
                (Field::ResidentNumberFront, true, text("7001011")),
            ]
        );
    }

    #[test]
    fn a_deeds_owner_is_read_without_their_name_and_a_corporations_number_apart() {
        let evidence = [read("owner", None), read("owner", Some("1101110123456"))];
        assert_eq!(
            told(Kind::TitleDeed, &evidence, ""),
            [
                (Field::Address, false, None),
                (Field::Owner, true, None),
                (Field::Owner, true, None),
                (
                    Field::CorporateRegistrationNumber,
                    true,
                    Some("1101110123456".to_owned())
                ),
            ]
        );
    }
}
