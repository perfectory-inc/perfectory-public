//! An organization: a 중개사무소 or a 사업자, which a member lists for.

pub mod notice;
pub mod store;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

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

/// 조직 하나.
#[derive(Clone, Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct Organization {
    /// 조직 id.
    pub organization_id: Uuid,
    /// 갈래.
    pub kind: Kind,
    /// 중개사무소는 명부의 상호, 사업자는 국세청이 맞다고 한 상호. 모르면 null.
    #[schema(required = true)]
    pub name: Option<String>,
    /// 중개사무소의 시군구 코드(5자리). 사업자는 null.
    #[schema(required = true)]
    pub sigungu_code: Option<String>,
    /// 중개사무소 등록번호 또는 사업자등록번호 10자리.
    pub registration_number: String,
    /// 영업 상태.
    pub standing: Standing,
}
