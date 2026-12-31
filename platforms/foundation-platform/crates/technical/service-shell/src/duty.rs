//! What a member may do in an organization they are in.
//!
//! Which role may do which is said by the database alone (`member.duties(kind, role)`), which every service and view
//! asks; these are its words. It is of the organization a request names, so a handler asks it and no [`Door`] does.
//!
//! [`Door`]: crate::Door

use serde::Serialize;
use utoipa::ToSchema;

/// 조직에서 할 수 있는 일. `oversee` 함께하는 사람과 그들이 담당하는 매물을 보고, 담당을 바꾼다. `manage_people` 초대 코드를 만들고, 함께하는 사람의 역할을 정하고, 내보낸다. `write_listings` 매물을 적고 고친다. `take_charge` 매물의 담당이 된다: 없으면 그 사람이 적은 매물은 다른 사람이 담당한다. `answer` 손님과의 대화에 답한다: 없으면 읽기만 한다. `offer` 받은 의뢰에 매물을 제안하고 활동지역을 정한다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum Duty {
    /// 함께하는 사람과 그들이 담당하는 매물을 보고, 담당을 바꾼다.
    Oversee,
    /// 함께하는 사람을 들이고, 역할을 정하고, 내보낸다.
    ManagePeople,
    /// 매물을 적고 고친다.
    WriteListings,
    /// 매물의 담당이 된다.
    TakeCharge,
    /// 손님과의 대화에 답한다.
    Answer,
    /// 의뢰에 제안하고 활동지역을 정한다.
    Offer,
}
