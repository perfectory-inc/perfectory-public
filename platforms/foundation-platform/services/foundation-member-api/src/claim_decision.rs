//! A confirmed business claim's decision once the lane `business_claim_place` placed its address: a broker office's
//! is refused (`x-member.broker_office`), an uncertain one, one its certificate does not bear out or a company agent's is
//! left to staff, and the member of any other joins its business.

use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::business::{business, place};
use crate::{audit, Queries};

impl Queries {
    /// Decides each claim whose address the lane `business_claim_place` placed and that has no decision yet, the
    /// oldest first, up to a page: a broker office's is refused (`x-member.broker_office`), an uncertain one or a
    /// company agent's is left to staff, and the member of any other joins its business. How many were decided.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn decide_placed_claims(&self, pool: &PgPool) -> anyhow::Result<usize> {
        let placed: Vec<PlacedClaim> = sqlx::query_as(
            "SELECT c.claim_id, c.member_id, c.business_no, c.trade_name, c.address_unit, c.named_offices, \
                    c.main_sector, c.main_item, p.place_id, c.power_of_attorney IS NOT NULL AS delegated, \
                    c.certificate_unread, \
                    EXISTS (SELECT FROM member.synthetic_member t WHERE t.member_id = c.member_id) \
                      AND EXISTS (SELECT FROM member.business b JOIN member.business_membership_current s USING (business_id) \
                                  WHERE b.business_no = c.business_no AND s.member_id <> c.member_id AND s.active) \
                      AS contested \
             FROM member.business_claim c JOIN member.business_claim_place p USING (claim_id) \
             WHERE NOT EXISTS (SELECT FROM member.business_claim_decision d WHERE d.claim_id = c.claim_id) \
             ORDER BY c.recorded_at LIMIT 100",
        )
        .fetch_all(pool)
        .await?;
        let decided = placed.len();
        for claim in placed {
            let mut tx = pool.begin().await?;
            let by_name = self.broker_words(&claim.trade_name);
            let by_sector = [&claim.main_sector, &claim.main_item]
                .into_iter()
                .flatten()
                .any(|kind| self.broker_sector(kind));
            let office = match &claim.place_id {
                Some(place_id) => {
                    self.broker_office(
                        &mut tx,
                        place_id,
                        claim.address_unit.as_deref(),
                        by_name,
                        &claim.named_offices,
                    )
                    .await?
                }
                None => None,
            };
            let decided = if by_sector {
                Decided::BrokerOffice {
                    office: None,
                    matched_by: "sector",
                }
            } else if let Some((office, "representative")) = office {
                // The 대표 in the building never refuses by itself: staff decide on the evidence card (owner 2026-12-21).
                Decided::NamedInBuilding(office)
            } else if let Some((office, "trade_name")) = office {
                Decided::BrokerOffice {
                    office: Some(office),
                    matched_by: "trade_name",
                }
            } else if claim.place_id.is_none() && (by_name || !claim.named_offices.is_empty()) {
                // An address the resolver cannot place passes only when nothing says broker.
                Decided::AddressUnchecked
            } else if claim.delegated {
                Decided::Delegated
            } else if claim.contested {
                Decided::Represented
            } else if claim.certificate_unread {
                Decided::Unconfirmed
            } else {
                Decided::Joined(claim.business_no.clone())
            };
            decide(&mut tx, claim.claim_id, claim.member_id, &decided).await?;
            tx.commit().await?;
        }
        Ok(decided)
    }

    /// Whether `trade_name`, its spaces removed, holds a word of a broker office's name (x-member.broker_office).
    fn broker_words(&self, trade_name: &str) -> bool {
        let compact: String = trade_name.chars().filter(|c| !c.is_whitespace()).collect();
        self.broker_office_words
            .iter()
            .any(|word| compact.contains(word.as_str()))
    }

    /// Whether a 주업태 or 주종목, its spaces removed, is a broker office's (`x-member.broker_office.sector_words`).
    fn broker_sector(&self, kind: &str) -> bool {
        let compact: String = kind.chars().filter(|c| !c.is_whitespace()).collect();
        self.broker_sector_words
            .iter()
            .any(|word| compact.contains(word.as_str()))
    }

    /// The open roster office in the building `place_id` that makes a claim at `unit` a broker office's: any, when its
    /// trade name holds a word (`by_name`); else one whose 대표 is the person (among `named`) and whose 동·층·호 may be
    /// the claim's ([`units_may_meet`]). Its key and what matched (x-member.broker_office).
    async fn broker_office(
        &self,
        tx: &mut sqlx::PgConnection,
        place_id: &str,
        unit: Option<&str>,
        by_name: bool,
        named: &[String],
    ) -> sqlx::Result<Option<((String, String), &'static str)>> {
        let offices: Vec<(String, String, Option<String>, bool)> = sqlx::query_as(
            "SELECT sigungu_code, registration_no, address_unit, sigungu_code || ':' || registration_no = ANY ($3) \
             FROM member.real_estate_broker_office \
             WHERE retired_by_load_id IS NULL AND status_name = $1 AND place_id = $2 \
             ORDER BY sigungu_code, registration_no",
        )
        .bind(&self.broker_office_open)
        .bind(place_id)
        .bind(named)
        .fetch_all(&mut *tx)
        .await?;
        if by_name {
            return Ok(offices
                .into_iter()
                .next()
                .map(|(sigungu_code, registration_no, _, _)| {
                    ((sigungu_code, registration_no), "trade_name")
                }));
        }
        Ok(offices
            .into_iter()
            .find(|(_, _, office_unit, is_named)| {
                *is_named && units_may_meet(unit, office_unit.as_deref())
            })
            .map(|(sigungu_code, registration_no, _, _)| {
                ((sigungu_code, registration_no), "representative")
            }))
    }
}

/// A confirmed claim the lane placed, waiting for its decision.
#[derive(sqlx::FromRow)]
struct PlacedClaim {
    claim_id: Uuid,
    member_id: Uuid,
    business_no: String,
    trade_name: String,
    address_unit: Option<String>,
    named_offices: Vec<String>,
    main_sector: Option<String>,
    main_item: Option<String>,
    place_id: Option<String>,
    delegated: bool,
    certificate_unread: bool,
    contested: bool,
}

/// Whether two 동·층·호 (`catalog_domain::unit_key`'s form, `101동 2층 201호`) may be one office's: they differ only when
/// both name a 호, or both a 동, and those differ; a 층 alone, or a unit on one side only, never sets them apart.
fn units_may_meet(claim: Option<&str>, office: Option<&str>) -> bool {
    fn part(unit: Option<&str>, mark: char) -> Option<&str> {
        unit?.split_whitespace().find(|piece| piece.ends_with(mark))
    }
    ['호', '동']
        .into_iter()
        .all(|mark| match (part(claim, mark), part(office, mark)) {
            (Some(one), Some(other)) => one == other,
            _ => true,
        })
}

/// What a confirmed claim came to.
enum Decided {
    /// The member joins the business of this number.
    Joined(String),
    /// A broker office's, by this match: the roster office of this key in the claim's building, or none (by sector).
    BrokerOffice {
        office: Option<(String, String)>,
        matched_by: &'static str,
    },
    /// The address could not be placed, and the trade name or the roster says broker: staff decide.
    AddressUnchecked,
    /// The person is the 대표 of this open roster office in the claim's building, no 호·동 setting them apart: staff
    /// decide, the office their evidence.
    NamedInBuilding((String, String)),
    /// A company agent's, the tax office confirming the 대표 they named: staff check the power of attorney and the
    /// seal certificate (verification brief 12.0z).
    Delegated,
    /// A test member's, of a business another member represents: they verified no name, so they take it over only when
    /// staff say so.
    Represented,
    /// The tax office did not confirm its trade name, address or 법인등록번호, and its certificate was not read to say
    /// them: staff look at the photo.
    Unconfirmed,
}

/// Records what the claim `claim_id` of `member_id` came to, once, with its audit event, and puts the member in the
/// business when it joins. A claim decided already is left as it is.
async fn decide(
    tx: &mut sqlx::PgConnection,
    claim_id: Uuid,
    member_id: Uuid,
    decided: &Decided,
) -> anyhow::Result<()> {
    let (outcome, office, matched_by) = match decided {
        Decided::Joined(_) => ("joined", None, None),
        Decided::BrokerOffice { office, matched_by } => {
            ("broker_office", office.as_ref(), Some(*matched_by))
        }
        Decided::AddressUnchecked => ("address_unchecked", None, None),
        Decided::NamedInBuilding(office) => ("named_in_building", Some(office), None),
        Decided::Delegated => ("delegated", None, None),
        Decided::Represented => ("represented", None, None),
        Decided::Unconfirmed => ("unconfirmed", None, None),
    };
    let recorded = sqlx::query(
        "INSERT INTO member.business_claim_decision \
         (claim_id, outcome, office_sigungu_code, office_registration_no, matched_by) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (claim_id) DO NOTHING",
    )
    .bind(claim_id)
    .bind(outcome)
    .bind(office.map(|(sigungu, _)| sigungu))
    .bind(office.map(|(_, registration)| registration))
    .bind(matched_by)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if recorded == 0 {
        return Ok(());
    }
    audit(
        &mut *tx,
        "business.claim_decided",
        "member:system",
        &member_id.to_string(),
        &json!({ "claim_id": claim_id, "outcome": outcome }),
    )
    .await?;
    if let Decided::Joined(business_no) = decided {
        let business_id = business(&mut *tx, business_no).await?;
        place(&mut *tx, business_id, member_id, None, true).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::units_may_meet;

    #[test]
    fn units_set_offices_apart_only_by_a_ho_or_a_dong_both_name() {
        assert!(units_may_meet(Some("3층 301호"), Some("3층 301호")));
        assert!(!units_may_meet(Some("3층 302호"), Some("3층 301호")));
        assert!(units_may_meet(Some("5층"), Some("3층 301호")));
        assert!(units_may_meet(None, Some("3층 301호")));
        assert!(!units_may_meet(Some("102동 3층"), Some("101동 3층 301호")));
        assert!(units_may_meet(Some("101동"), Some("101동 3층 301호")));
    }
}
