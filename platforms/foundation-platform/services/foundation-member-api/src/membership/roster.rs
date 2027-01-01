//! What the broker roster says of the people of an office now: the one word a customer is told of who someone is.
//!
//! A member's version names the roster's row that proved them, and [`NOW`] follows that person to the row they have now.
//! Whom the roster did not hold when they came in has none until it does: every day it is asked again of them by the
//! name their identity verification gave ([`RosterWatch`]).

use std::{sync::Arc, time::Duration};

use anyhow::anyhow;
use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use catalog_domain::real_estate_broker::{BrokerMatch, BrokerVerifyQuery};
use foundation_shared_kernel::{MemberId, OrganizationId};
use serde::Serialize;
use serde_json::json;
use service_shell::{commit, Round};
use sqlx::PgPool;
use utoipa::ToSchema;

use super::{
    store::{self, By, Change},
    Role,
};
use crate::{claim::office::role_of, identity, vault::Vault};

/// The row the roster holds now of the person the row `v.roster_person_id` proved, at the same office.
///
/// Joined laterally to a `member.membership_version v`. Their licence may be another since: a 중개보조원 becomes a
/// 공인중개사.
pub const NOW: &str = "SELECT now.id, now.member_kind_name, now.position_name \
     FROM member.real_estate_broker_member proven JOIN member.real_estate_broker_member now \
       ON now.sigungu_code = proven.sigungu_code AND now.registration_no = proven.registration_no \
      AND now.name_key = proven.name_key AND now.retired_by_load_id IS NULL \
    WHERE proven.id = v.roster_person_id \
    ORDER BY now.license_key IS NOT DISTINCT FROM proven.license_key DESC, now.id LIMIT 1";

/// 중개사 명부가 지금 적은 그 사람. 대표가 정한 역할과 다를 수 있다.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct RosterPerson {
    /// 명부의 종별 그대로: 공인중개사, 중개보조원, 중개인, 법인. 명부가 비워 두었으면 null.
    #[schema(required = true)]
    pub division: Option<String>,
    /// 명부대로면 어느 역할인가. 대표가 아닌 공인중개사가 소속공인중개사(`broker`)다.
    pub role: Role,
}

impl RosterPerson {
    /// The person of a row's 종별 and 직위.
    #[must_use]
    pub fn new(division: Option<String>, position: Option<&str>) -> Self {
        Self {
            role: role_of(division.as_deref(), position),
            division,
        }
    }
}

/// The roster's current row of `name` at an office; none when it holds no such person there.
///
/// # Errors
/// The roster cannot be asked.
pub(super) async fn at_office(
    roster: &VerifyRealEstateBroker,
    name: &str,
    registration_number: &str,
    sigungu_code: Option<&str>,
) -> anyhow::Result<Option<BrokerMatch>> {
    let Ok(query) = BrokerVerifyQuery::parse(name, None, Some(registration_number)) else {
        return Ok(None);
    };
    let answer = roster.execute(&query).await;
    let found = answer
        .map_err(|_| anyhow!("the roster could not be asked"))?
        .found;
    // A registration number is the office's only within its 시군구.
    Ok(found.filter(|found| found.sigungu_code.as_deref() == sigungu_code))
}

/// The look of [`RosterWatch`].
const ASKS: Round = Round {
    name: "member.roster",
    every: Duration::from_hours(24),
    late: Duration::from_hours(25),
};

/// Asks the roster again, every day, of the people of offices it did not hold.
pub struct RosterWatch {
    /// The member store.
    pub pool: PgPool,
    /// What opens their names.
    pub vault: Arc<dyn Vault>,
    /// The roster.
    pub roster: VerifyRealEstateBroker,
}

impl RosterWatch {
    /// Looks every day for as long as the service runs.
    pub async fn run(self) {
        let look = || async {
            let (asked, listed) = self.look().await?;
            Ok(Some(json!({ "asked": asked, "listed": listed })))
        };
        ASKS.run(self.pool.clone(), look).await;
    }

    /// Asks of each person of an office whom no row of the roster proved: how many were asked of, and how many it holds
    /// now, whose place names the row from then on.
    ///
    /// # Errors
    /// The store, the vault or the roster failed.
    pub async fn look(&self) -> anyhow::Result<(usize, usize)> {
        let unproven: Vec<(OrganizationId, MemberId, String, Option<String>)> = sqlx::query_as(
            "SELECT m.organization_id, m.member_id, o.registration_number, o.sigungu_code FROM member.membership m \
             JOIN member.membership_version v USING (organization_id, member_id, version) \
             JOIN member.organization o USING (organization_id) \
             WHERE m.active AND m.kind = 'brokerage' AND v.roster_person_id IS NULL \
             ORDER BY m.organization_id, m.member_id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut listed = 0;
        for (organization_id, member_id, number, sigungu_code) in &unproven {
            let name = identity::verified_name(&self.pool, self.vault.as_ref(), *member_id).await?;
            let Some(name) = name else {
                continue;
            };
            let found = at_office(&self.roster, &name, number, sigungu_code.as_deref()).await?;
            let Some(row) = found.and_then(|found| found.roster_member_id) else {
                continue;
            };
            let mut tx = self.pool.begin().await?;
            let change = Change::Listed(row);
            listed += usize::from(
                store::change(&mut tx, *organization_id, *member_id, change, By::Service).await?,
            );
            commit(tx).await?;
        }
        Ok((unproven.len(), listed))
    }
}
