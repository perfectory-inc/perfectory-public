//! A listing's rows.
//!
//! Every version it ever had (`listing.listing_version`, the record, only appended to) and the one row
//! of what it is now (`listing.listing`), which its versions can make again. [`commit_in`] is the one place either is
//! written.

use anyhow::{ensure, Context as _};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::{types::Json, PgConnection};
use uuid::Uuid;

use super::state::{ClosedReason, Publication, PublicationWord, Revision, State, Step, Way};
use crate::{
    audit::{audit_object, Actor},
    fields::{lines, Contract, Fields},
    members::OrganizationKind,
};

/// Who lists a listing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Organization {
    /// The office or the business.
    pub organization_id: Uuid,
    /// Which of the two.
    pub kind: OrganizationKind,
}

/// What a listing is now.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Listing {
    /// Its id.
    pub listing_id: Uuid,
    /// Its newest version.
    pub version: i32,
    /// What is out of it and what is being changed.
    pub state: State,
    /// Who lists it, none of one imported before anyone said whose it is.
    pub organization: Option<Organization>,
    /// The member who answers for it.
    pub owner: Option<Uuid>,
    /// The newest version's fields.
    pub body: Fields,
    /// The fields of its last version that nothing of was being changed, the public's while it is published; of one there
    /// never was, the newest's.
    pub standing: Fields,
    /// The contract its newest version was written under.
    pub contract: String,
    /// When it was last put out.
    pub published_at: Option<DateTime<Utc>>,
    /// When a person last changed it.
    pub updated_at: DateTime<Utc>,
    /// Whether its office agreed to sell it together with the platform's brokerage ([`Self::shared`]).
    pub co_brokerage: bool,
}

/// What of `fields` says which land and which floor a listing offers: the values read of them hold while it stays.
///
/// What a parcel or a building has (its water, its floor height) is no part of it, nor is a number: land is its place, once
/// it has one.
#[must_use]
pub fn offered(fields: &Fields) -> Value {
    let land: Value = lines(fields, "parcels")
        .map(|parcel| json!(parcel.get("place_id").or_else(|| parcel.get("pnu"))))
        .collect();
    let spaces: Value = lines(fields, "spaces")
        .map(|space| {
            [
                "building_register_key",
                "unit_id",
                "name",
                "floors",
                "area_m2",
            ]
            .map(|name| space.get(name))
        })
        .map(|space| json!(space))
        .collect();
    json!([
        land,
        spaces,
        fields.get("scope"),
        fields.get("excluded_place_ids"),
    ])
}

impl Listing {
    /// A listing just made, its first version a draft.
    #[must_use]
    pub fn made(
        organization: Organization,
        owner: Option<Uuid>,
        body: Fields,
        contract: &Contract,
    ) -> Self {
        Self {
            listing_id: Uuid::now_v7(),
            version: 1,
            state: State::MADE,
            organization: Some(organization),
            owner,
            standing: body.clone(),
            body,
            contract: contract.id.clone(),
            published_at: None,
            updated_at: Utc::now(),
            co_brokerage: false,
        }
    }

    /// Whether it is sold together with the platform's brokerage: agreed to, and an office's that others may see. One made
    /// private is written as agreed to no more.
    #[must_use]
    pub fn shared(&self) -> bool {
        self.co_brokerage
            && matches!(self.way(), Way::Brokered)
            && matches!(self.visibility(), Some("public" | "verified_business"))
    }

    /// Who may see it while it is out.
    #[must_use]
    pub fn visibility(&self) -> Option<&str> {
        self.standing.get("visibility").and_then(Value::as_str)
    }

    /// Who sells it.
    #[must_use]
    pub const fn way(&self) -> Way {
        match self.organization {
            Some(Organization {
                kind: OrganizationKind::Brokerage,
                ..
            }) => Way::Brokered,
            _ => Way::Direct,
        }
    }

    /// Its office or business.
    #[must_use]
    pub fn organization_id(&self) -> Option<Uuid> {
        self.organization.map(|of| of.organization_id)
    }

    /// The listing once a next version says `body` and leaves it at `to`.
    #[must_use]
    pub fn next(&self, to: (Publication, Revision), body: Fields) -> Self {
        let version = self.version + 1;
        let state = self.state.after(version, to.0, to.1);
        let stands = to.1 == Revision::None || to.0 == Publication::Unpublished;
        let goes_out =
            to.0 == Publication::Published && self.state.publication != Publication::Published;
        Self {
            version,
            state,
            standing: if stands { &body } else { &self.standing }.clone(),
            body,
            published_at: if goes_out {
                Some(Utc::now())
            } else {
                self.published_at
            },
            ..self.clone()
        }
    }

    /// The listing once `step`, which writes no field, took it to `to`: what goes on being changed or goes out is what
    /// the newest version says, and what ends or is given up leaves what stood.
    #[must_use]
    pub fn stepped(&self, step: Step, to: (Publication, Revision)) -> Self {
        let goes_on = matches!(
            step,
            Step::Edit { .. }
                | Step::Submit
                | Step::Publish
                | Step::Approve
                | Step::Reject
                | Step::Withdraw
        );
        let body = if goes_on { &self.body } else { &self.standing };
        Self {
            updated_at: Utc::now(),
            ..self.next(to, body.clone())
        }
    }

    /// Its newest version in the contract's shape.
    #[must_use]
    pub fn document(&self) -> Value {
        document(
            self.listing_id,
            self.version,
            self.published_at,
            self.updated_at,
            self.body.clone(),
        )
    }

    fn says(&self) -> Value {
        json!({
            "version": self.version,
            "publication": self.state.publication.word(),
            "revision": self.state.revision,
            "closed_reason": self.state.publication.closed_reason(),
            "organization_id": self.organization_id(),
        })
    }
}

/// A version in the contract's shape: what its row says over its fields.
#[must_use]
pub fn document(
    listing_id: Uuid,
    version: i32,
    published_at: Option<DateTime<Utc>>,
    updated_at: DateTime<Utc>,
    mut fields: Fields,
) -> Value {
    fields.insert("listing_id".to_owned(), json!(listing_id));
    fields.insert("version".to_owned(), json!(version));
    fields.insert("updated_at".to_owned(), json!(updated_at));
    if let Some(published_at) = published_at {
        fields.insert("published_at".to_owned(), json!(published_at));
    }
    Value::Object(fields)
}

#[derive(sqlx::FromRow)]
struct Row {
    listing_id: Uuid,
    version: i32,
    publication: PublicationWord,
    closed_reason: Option<ClosedReason>,
    revision: Revision,
    published_version: Option<i32>,
    revision_version: Option<i32>,
    organization_id: Option<Uuid>,
    organization_kind: Option<OrganizationKind>,
    owner_member_id: Option<Uuid>,
    body: Json<Fields>,
    standing: Json<Fields>,
    contract: String,
    published_at: Option<DateTime<Utc>>,
    updated_at: DateTime<Utc>,
    co_brokerage: bool,
}

/// The listing `listing_id` as it is now.
///
/// # Errors
/// The store refuses the read.
pub async fn load(reads: &mut PgConnection, listing_id: Uuid) -> anyhow::Result<Option<Listing>> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT l.listing_id, l.version, l.publication, l.closed_reason, l.revision, l.published_version, \
                l.revision_version, l.organization_id, l.organization_kind, l.owner_member_id, v.body, \
                l.body AS standing, v.contract, l.published_at, l.updated_at, l.co_brokerage \
           FROM listing.listing l JOIN listing.listing_version v USING (listing_id, version) WHERE l.listing_id = $1",
    )
    .bind(listing_id)
    .fetch_optional(reads)
    .await?;
    row.map(|row| {
        Ok(Listing {
            listing_id: row.listing_id,
            version: row.version,
            state: State {
                publication: Publication::of(row.publication, row.closed_reason)
                    .with_context(|| format!("listing {listing_id} has no such publication"))?,
                revision: row.revision,
                published_version: row.published_version,
                revision_version: row.revision_version,
            },
            organization: row.organization_id.zip(row.organization_kind).map(
                |(organization_id, kind)| Organization {
                    organization_id,
                    kind,
                },
            ),
            owner: row.owner_member_id,
            body: row.body.0,
            standing: row.standing.0,
            contract: row.contract,
            published_at: row.published_at,
            updated_at: row.updated_at,
            co_brokerage: row.co_brokerage,
        })
    })
    .transpose()
}

/// [`load`], kept as it is until the transaction ends: whoever writes a listing reads it so.
///
/// # Errors
/// The store refuses the read.
pub async fn load_to_write(
    tx: &mut PgConnection,
    listing_id: Uuid,
) -> anyhow::Result<Option<Listing>> {
    // On its own: a row waited for is read again alone, not with the version it is joined to.
    sqlx::query("SELECT FROM listing.listing WHERE listing_id = $1 FOR UPDATE")
        .bind(listing_id)
        .execute(&mut *tx)
        .await?;
    load(tx, listing_id).await
}

/// Whether `now` offers what `before` did, land and floors, and whether at least the same parcels.
fn stays(before: Option<&Listing>, now: &Listing) -> (bool, bool) {
    before.map_or((false, false), |before| {
        let [was, is] = [&before.standing, &now.standing].map(offered);
        (was == is, was[0] == is[0] && was[3] == is[3])
    })
}

/// Who writes a version, what they do, and what their audit event says beside it.
#[derive(Clone, Copy, Debug)]
pub struct Write<'a> {
    /// What is done: `listing.<action>` in the audit log.
    pub action: &'a str,
    /// Who does it; none for the import, whose run is on record elsewhere.
    pub actor: Option<Actor<'a>>,
    /// The member who writes it, none for staff and our own programs.
    pub member: Option<Uuid>,
    /// What they write it as (`representative`, `broker`, `assistant`, `business`, `staff`, `system`).
    pub written_as: &'a str,
    /// Why, in the words the audit event keeps: a rejection's reach the lister.
    pub reason: Option<&'a str>,
    /// What else the audit event says.
    pub beside: Option<&'a Value>,
}

/// Writes `now`, the listing `before` with its next version ([`Listing::next`]) or a new one.
///
/// The version, the listing's row and the audit event are written, or none of them. `key` is what its maker calls a new one, so that asking twice makes one.
///
/// `before` is read by [`load_to_write`] in the same transaction.
///
/// # Errors
/// The store refuses the write, or `before` is not what the listing is.
pub async fn commit_in(
    tx: &mut PgConnection,
    contract: &Contract,
    before: Option<&Listing>,
    now: &Listing,
    key: Option<&str>,
    write: &Write<'_>,
) -> anyhow::Result<()> {
    let organization_kind = now.organization.map(|of| of.kind);
    let publication = now.state.publication;
    sqlx::query(
        "INSERT INTO listing.listing_version (listing_id, version, publication, revision, closed_reason, \
             organization_id, organization_kind, owner_member_id, contract, body, published_at, updated_at, written_by, \
             written_as, action, co_brokerage) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
    )
    .bind(now.listing_id)
    .bind(now.version)
    .bind(publication.word())
    .bind(now.state.revision)
    .bind(publication.closed_reason())
    .bind(now.organization_id())
    .bind(organization_kind)
    .bind(now.owner)
    .bind(&now.contract)
    .bind(Json(&now.body))
    .bind(now.published_at)
    .bind(now.updated_at)
    .bind(write.member)
    .bind(write.written_as)
    .bind(write.action)
    .bind(now.shared())
    .execute(&mut *tx)
    .await?;
    let parcels: Vec<&Fields> = lines(&now.standing, "parcels").collect();
    let first = |name: &str| parcels.first()?.get(name)?.as_str();
    let places: Vec<Option<&str>> = parcels
        .iter()
        .map(|parcel| parcel.get("place_id")?.as_str())
        .collect();
    let (same_land, same_parcels) = stays(before, now);
    let written = sqlx::query(if before.is_none() {
        "INSERT INTO listing.listing (listing_id, version, publication, revision, published_version, revision_version, \
             closed_reason, organization_id, organization_kind, owner_member_id, visibility, place_id, pnu, \
             unresolved_reason, filterable, body, published_at, updated_at, idempotency_key, co_brokerage, ask_on, now_at) \
         SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $21, \
                listing.today() + $22::int, $24 WHERE NOT $20 AND NOT $23"
    } else {
        // The point and today's number are its first place's, and the values and where they are now its land's: of another
        // they are read again. Of the same parcels they stay until they are, whatever else is offered there.
        "UPDATE listing.listing SET version = $2, publication = $3, revision = $4, published_version = $5, \
             revision_version = $6, closed_reason = $7, organization_id = $8, organization_kind = $9, \
             contract_ends_on = CASE WHEN organization_id IS NOT DISTINCT FROM $8 THEN contract_ends_on END, \
             owner_member_id = $10, visibility = $11, place_id = $12, pnu = CASE WHEN $23 THEN pnu ELSE $13 END, unresolved_reason = $14, \
             now_at = CASE WHEN $23 THEN now_at ELSE $24 END, \
             filterable = $15, body = $16, published_at = $17, updated_at = $18, \
             idempotency_key = coalesce(idempotency_key, $19), co_brokerage = $21, \
             ask_on = coalesce(listing.today() + $22::int, ask_on), asked_at = CASE WHEN $22::int IS NULL THEN asked_at END, \
             lapses_on = CASE WHEN $22::int IS NULL THEN lapses_on END, \
             point = CASE WHEN place_id = $12 THEN point END, address = CASE WHEN place_id = $12 THEN address END, \
             enclosing_complex_id = CASE WHEN place_id = $12 THEN enclosing_complex_id END, \
             enclosing_complex_name = CASE WHEN place_id = $12 THEN enclosing_complex_name END, \
             zone_name = CASE WHEN place_id = $12 THEN zone_name END, \
             built_year = CASE WHEN $20 THEN built_year END, building_name = CASE WHEN $20 THEN building_name END, \
             floor_label = CASE WHEN $20 THEN floor_label END, unit_name = CASE WHEN $20 THEN unit_name END, \
             land_category_codes = CASE WHEN $23 THEN land_category_codes END, \
             area_m2 = CASE WHEN $23 AND body->'scope' IS NOT DISTINCT FROM $16::jsonb->'scope' THEN area_m2 END, \
             floor_area_m2 = CASE WHEN $20 THEN floor_area_m2 END, \
             zone_codes = CASE WHEN $23 THEN zone_codes END, \
             price_per_m2 = CASE WHEN $23 THEN price_per_m2 END, \
             last_trade_month = CASE WHEN $23 THEN last_trade_month END, \
             has_building = CASE WHEN $23 THEN has_building END, \
             place_read_at = CASE WHEN $20 THEN place_read_at END, place_taken_at = NULL \
         WHERE listing_id = $1 AND version = $2 - 1"
    })
    .bind(now.listing_id)
    .bind(now.version)
    .bind(publication.word())
    .bind(now.state.revision)
    .bind(now.state.published_version)
    .bind(now.state.revision_version)
    .bind(publication.closed_reason())
    .bind(now.organization_id())
    .bind(organization_kind)
    .bind(now.owner)
    .bind(now.visibility())
    .bind(first("place_id"))
    .bind(first("pnu"))
    .bind(first("place_unresolved_reason"))
    .bind(contract.filterable(&now.standing))
    .bind(Json(&now.standing))
    .bind(now.published_at)
    .bind(now.updated_at)
    .bind(key)
    .bind(same_land)
    .bind(now.shared())
    .bind(contract.starts_anew(write.action, before, now))
    .bind(same_parcels)
    .bind(places)
    .execute(&mut *tx)
    .await?;
    ensure!(
        written.rows_affected() == 1,
        "listing {} was not read to be written",
        now.listing_id
    );
    tell(tx, before, now, write).await
}

/// The audit event of `write`, when it has an actor.
async fn tell(
    tx: &mut PgConnection,
    before: Option<&Listing>,
    now: &Listing,
    write: &Write<'_>,
) -> anyhow::Result<()> {
    let Some(actor) = write.actor else {
        return Ok(());
    };
    let mut after = now.says();
    after["written_by"] = json!(write.member);
    after["written_as"] = json!(write.written_as);
    for (name, said) in write
        .beside
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        after[name] = said.clone();
    }
    audit_object(
        tx,
        "listing",
        &format!("listing.{}", write.action),
        actor,
        &now.listing_id.to_string(),
        before.map(Listing::says).as_ref(),
        &after,
        write.reason,
    )
    .await
    .context("the write's audit event could not be written")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agreeing_to_share_moves_nothing_a_review_waits_with() {
        let says = |price: i64, visibility: &str| -> Fields {
            [
                ("sale_price_krw".to_owned(), json!(price)),
                ("visibility".to_owned(), json!(visibility)),
            ]
            .into_iter()
            .collect()
        };
        let listing = |kind, visibility| Listing {
            listing_id: Uuid::nil(),
            version: 3,
            state: State {
                publication: Publication::Published,
                revision: Revision::InReview,
                published_version: Some(2),
                revision_version: Some(3),
            },
            organization: Some(Organization {
                organization_id: Uuid::nil(),
                kind,
            }),
            owner: None,
            body: says(2, visibility),
            standing: says(1, visibility),
            contract: String::new(),
            published_at: None,
            updated_at: Utc::now(),
            co_brokerage: true,
        };
        let before = listing(OrganizationKind::Brokerage, "public");
        let next = before.next(
            (before.state.publication, before.state.revision),
            before.body.clone(),
        );
        assert_eq!(
            (next.standing, next.body, next.state.published_version),
            (before.standing, before.body, Some(2))
        );
        assert_eq!(next.updated_at, before.updated_at);
        for (kind, visibility, shared) in [
            (OrganizationKind::Brokerage, "public", true),
            (OrganizationKind::Brokerage, "verified_business", true),
            (OrganizationKind::Brokerage, "private", false),
            (OrganizationKind::Business, "public", false),
        ] {
            assert_eq!(listing(kind, visibility).shared(), shared, "{visibility}");
        }
    }

    #[test]
    fn what_is_read_of_the_land_holds_until_another_land_or_floor_is_offered() {
        let fields = |parcel: Value, space: Value, scope: &str| -> Fields {
            [
                ("parcels".to_owned(), json!([parcel])),
                ("spaces".to_owned(), json!([space])),
                ("scope".to_owned(), json!(scope)),
            ]
            .into_iter()
            .collect()
        };
        let parcel = json!({ "pnu": "1", "place_id": "p1" });
        let space = json!({ "space_id": "a", "pnu": "1", "floors": [1], "area_m2": 10 });
        let before = offered(&fields(parcel.clone(), space.clone(), "part"));
        let told = fields(
            json!({ "pnu": "1", "place_id": "p1", "water_available": true }),
            json!({ "space_id": "b", "pnu": "1", "floors": [1], "area_m2": 10, "ceiling_height_m": 6 }),
            "part",
        );
        assert_eq!(offered(&told), before);
        // The same land under another number.
        let renumbered = fields(
            json!({ "pnu": "2", "place_id": "p1" }),
            json!({ "pnu": "2", "floors": [1], "area_m2": 10 }),
            "part",
        );
        assert_eq!(offered(&renumbered), before);
        for other in [
            fields(
                json!({ "pnu": "1", "place_id": "p2" }),
                space.clone(),
                "part",
            ),
            // One whose place is not known yet is read once it is.
            fields(json!({ "pnu": "1" }), space.clone(), "part"),
            fields(
                parcel.clone(),
                json!({ "pnu": "1", "floors": [2], "area_m2": 10 }),
                "part",
            ),
            fields(parcel, space, "all"),
        ] {
            assert_ne!(offered(&other), before);
        }
    }
}
