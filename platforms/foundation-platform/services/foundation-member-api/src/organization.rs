//! An organization: a 중개사무소 or a 사업자, which a member lists for.

pub mod notice;
pub mod store;

use foundation_shared_kernel::OrganizationId;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// 조직의 갈래.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = OrganizationKind)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// 중개사무소.
    Brokerage,
    /// 사업자(직거래).
    Business,
}

/// 조직의 영업 상태. 중개사무소는 명부, 사업자는 국세청의 말로 정한다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = OrganizationStanding)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// 영업 중.
    Open,
    /// 멈춤(휴업·업무정지, 명부에서 한 번 안 보임). 소속은 그대로이고 매물만 보이지 않는다.
    Paused,
    /// 닫힘(폐업).
    Closed,
}

/// 사업장의 영업 상태. 국세청의 마지막 말이다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum WorkplaceStanding {
    /// 영업 중.
    Open,
    /// 휴업.
    Paused,
    /// 폐업.
    Closed,
    /// 본점 번호로 합쳐지며 닫혔다(사업자단위과세 전환). 사업은 이어진다.
    Merged,
}

/// 사업자의 사업장 하나. 사업자등록번호마다 하나다.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct Workplace {
    /// 사업자등록번호 10자리.
    pub registration_number: String,
    /// 상호. 모르면 null.
    #[schema(required = true)]
    pub trade_name: Option<String>,
    /// 영업 상태.
    pub standing: WorkplaceStanding,
}

/// 조직 하나. 사업자는 개인사업자 한 사람이나 법인 하나이고, 사업장이 여럿일 수 있다.
#[derive(Clone, Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct Organization {
    /// 조직 id.
    #[schema(value_type = uuid::Uuid)]
    pub organization_id: OrganizationId,
    /// 갈래.
    pub kind: Kind,
    /// 중개사무소는 명부의 상호, 사업자는 국세청이 맞다고 한 상호. 모르면 null.
    #[schema(required = true)]
    pub name: Option<String>,
    /// 중개사무소의 시군구 코드(5자리). 사업자는 null.
    #[schema(required = true)]
    pub sigungu_code: Option<String>,
    /// 중개사무소 등록번호. 사업자는 null 이고, 번호는 `workplaces` 에 있다.
    #[schema(required = true)]
    pub registration_number: Option<String>,
    /// 법인의 법인등록번호 13자리. 국세청이 맞다고 한 것만 있고, 그 밖에는 null.
    #[schema(required = true)]
    pub corporate_registration_number: Option<String>,
    /// 사업자의 사업장들, 먼저 들어온 것부터. 중개사무소는 비어 있다.
    #[sqlx(json)]
    pub workplaces: Vec<Workplace>,
    /// 영업 상태. 사업자는 사업장 하나라도 열려 있으면 열려 있다.
    pub standing: Standing,
}

/// The middle two digits of a 사업자등록번호, which say whose it is (국세청's 부여 기준).
fn middle(registration_number: &str) -> &str {
    registration_number.get(3..5).unwrap_or_default()
}

/// Whether a 사업자등록번호 is a corporation's, or a body's counted as one.
#[must_use]
pub fn is_corporation(registration_number: &str) -> bool {
    ("81"..="88").contains(&middle(registration_number))
}

/// Whether a 사업자등록번호 is the head office's of a company for profit.
#[must_use]
pub fn is_head_office(registration_number: &str) -> bool {
    matches!(middle(registration_number), "81" | "86" | "87" | "88")
}

/// Whether the certificate of a 사업자등록번호 always names a 법인등록번호: a company's for profit, its head office or a
/// branch. A body may have none, and the state and a foreign company write it otherwise.
#[must_use]
pub fn has_corporate_number(registration_number: &str) -> bool {
    is_head_office(registration_number) || middle(registration_number) == "85"
}

#[cfg(test)]
mod tests {
    use super::{has_corporate_number, is_corporation, is_head_office};

    #[test]
    fn a_numbers_middle_digits_say_whose_it_is() {
        for (number, corporation, head_office, numbered) in [
            ("9997900001", false, false, false),
            ("9998000001", false, false, false),
            ("9998100001", true, true, true),
            ("9998200001", true, false, false),
            ("9998500001", true, false, true),
            ("9998800001", true, true, true),
            ("9998900001", false, false, false),
            ("9999900001", false, false, false),
            ("", false, false, false),
        ] {
            assert_eq!(
                (
                    is_corporation(number),
                    is_head_office(number),
                    has_corporate_number(number)
                ),
                (corporation, head_office, numbered),
                "{number}"
            );
        }
    }
}
