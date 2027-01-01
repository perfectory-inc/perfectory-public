//! The 부동산중개업 lanes of the land-attribute export: the AL_D172 roster of the people
//! of brokerage offices. Same reader, same
//! handoff; only the layout below is theirs.

use lakehouse_domain::SILVER_REAL_ESTATE_BROKER_MEMBER;

use super::{run_lane, Lane, Member};

// The national AL_D172 roster: every 공인중개사, 중개보조원, 중개인 and 법인 registered to an
// office, with their 자격증번호 where they hold one.
pub(super) const REAL_ESTATE_BROKER_MEMBER_LANE: Lane = Lane {
    env_prefix: "FOUNDATION_PLATFORM_REAL_ESTATE_BROKER_MEMBER",
    contract: &SILVER_REAL_ESTATE_BROKER_MEMBER,
    expected_header: &[
        "법정동코드",
        "법정동명",
        "등록번호",
        "사업자상호",
        "중개업자명",
        "중개업자종별코드",
        "중개업자종별명",
        "자격증번호",
        "자격증취득일",
        "직위구분코드",
        "직위구분명",
        "데이터기준일자",
    ],
    csv_columns: &[
        Some("sigungu_code"),
        Some("sigungu_name"),
        Some("registration_no"),
        Some("office_name"),
        Some("member_name"),
        Some("member_kind_code"),
        Some("member_kind_name"),
        Some("license_no"),
        Some("license_acquired_on"),
        Some("position_code"),
        Some("position_name"),
        Some("data_reference_date"),
    ],
    member: Member::Named("AL_D172_{region}_{vintage}.csv"),
    pnu_position: None,
    delimiter: None,
    changes: None,
};

/// Exports every office's roster through the shared handoff transport.
///
/// # Errors
/// Refuses header drift, ambiguous members, and failed IO.
pub async fn run_real_estate_broker_member() -> anyhow::Result<()> {
    run_lane(&REAL_ESTATE_BROKER_MEMBER_LANE).await
}
