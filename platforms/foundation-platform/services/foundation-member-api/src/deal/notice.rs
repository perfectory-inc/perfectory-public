//! The words a member reads before they ask: when the fee is paid, and who sees their contact.
//!
//! Each version of `member.deal_notice` keeps its own, so what a request was agreed by can be read again as it was.

use chrono::{DateTime, Utc};
use foundation_shared_kernel::{DealRequestId, ListingId};
use serde::{Deserialize, Serialize};
use sqlx::{types::Json, FromRow, PgConnection};
use utoipa::ToSchema;

use super::{Side, Status};

/// The words of a notice `n`, with its fee in them.
pub(super) const FILLED: &str =
    "replace(n.words::text, '{fee}', trim_scale(n.fee_percent)::text)::jsonb AS words";

/// 한 판의 글 전부. 요율이 이미 들어 있어 그대로 보이면 된다.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DealNoticeWords {
    /// 공장 찾기 도움받기(사는 의뢰).
    pub buy: DealTerms,
    /// 중개 맡기기(파는 의뢰).
    pub sell: DealTerms,
    /// 직거래 매물 하나의 중개 맡기기(사는 의뢰).
    pub one: DealTerms,
    /// 직거래 매물에 직접 연락할 때 내는 것.
    pub direct_fee: String,
    /// 직거래 매물의 중개를 맡길 때 내는 것.
    pub entrust_fee: String,
    /// 팔 곳을 맡길 때 내는 것.
    pub sell_fee: String,
    /// What is added once local offices are told, `{count}` of them.
    #[serde(skip_serializing)]
    #[schema(ignore)]
    offices_told: SeenBy,
}

/// 의뢰하기 전에 읽는 것: 중개보수를 언제 누가 내는지와 누가 이름과 연락처를 보는지.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DealTerms {
    /// 얼마를 언제 내나.
    pub fee: String,
    /// 그 아래에 푸는 말.
    pub what: String,
    /// 조건들.
    pub points: Vec<DealPoint>,
    /// 의뢰하는 단추 위에 적는 한 줄.
    pub line: String,
    /// 누가 회원의 이름과 연락처를 보나.
    pub seen_by: Vec<SeenBy>,
}

/// 중개보수의 조건 하나.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DealPoint {
    /// 무엇에 관한 것인가.
    pub code: DealPointCode,
    /// 글.
    pub text: String,
}

/// 중개보수의 조건.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DealPointCode {
    /// 중개법인이 소개한 것을 살 때만 낸다.
    OnlyIntroduced,
    /// 이미 보고 있던 것은 소개한 것으로 치지 않는다.
    KnownBefore,
    /// 직접 연락하면 없다.
    DirectIsFree,
    /// 다른 중개사에게도 함께 맡길 수 있다.
    OthersToo,
    /// 거래가 안 되면 내지 않는다.
    NoDealNoFee,
}

/// 회원의 이름과 연락처, 또는 조건을 보는 사람들.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SeenBy {
    /// 누구인가.
    pub code: SeenByCode,
    /// 글.
    pub text: String,
    /// 그 아래에 푸는 말.
    #[schema(required = true)]
    pub note: Option<String>,
}

/// 누가 보나.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SeenByCode {
    /// 의뢰를 맡는 중개법인의 담당자와 관리자: 이름과 연락처.
    Staff,
    /// 지역 중개사무소에 물어볼 수 있다: 조건만.
    OfficesMayBeAsked,
    /// 지역 중개사무소에 물어보았다: 조건만.
    OfficesTold,
}

impl DealNoticeWords {
    /// Who sees what of a request of `side` that is `status`, once `offices_told` offices were told of it: no one once it
    /// ended, and no office once a sale is signed.
    fn seen_by(self, side: Side, status: Status, offices_told: i64) -> Vec<SeenBy> {
        if status == Status::Ended {
            return Vec::new();
        }
        let Self {
            buy,
            sell,
            offices_told: mut told,
            ..
        } = self;
        let terms = match side {
            Side::Buy => buy,
            Side::Sell => sell,
        };
        let mut seen: Vec<_> = terms
            .seen_by
            .into_iter()
            .filter(|each| each.code == SeenByCode::Staff)
            .collect();
        if offices_told > 0 && status != Status::Settling {
            told.text = told.text.replace("{count}", &offices_told.to_string());
            seen.push(told);
        }
        seen
    }
}

/// 회원이 동의한 한 번: 그때 읽은 판과 그 글 그대로.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct DealAgreed {
    /// 동의한 때.
    pub at: DateTime<Utc>,
    /// 중개를 맡긴 직거래 매물. 의뢰 전체에 한 동의면 null.
    #[schema(required = true)]
    #[schema(value_type = Option<uuid::Uuid>)]
    pub listing_id: Option<ListingId>,
    /// 읽은 판(`GET /v1/deal-notice` 의 `version`).
    pub notice_version: i32,
    /// 그 판의 요율: 거래금액의 몇 퍼센트인가.
    pub fee_percent: f64,
    /// 정보를 넘기는 데 동의한 약관의 판. 전문은 `GET /v1/terms/versions` 의 같은 `terms_id`.
    pub terms_id: String,
    /// 그 판의 글.
    pub terms: DealTerms,
}

#[derive(FromRow)]
struct AgreedRow {
    at: DateTime<Utc>,
    listing_id: Option<ListingId>,
    notice_version: i32,
    fee_percent: f64,
    terms_id: String,
    words: Json<DealNoticeWords>,
}

/// Who sees what of the request `request_id` as it stands, and all its member agreed to, the newest first.
///
/// # Errors
/// The store cannot be read.
pub(super) async fn read_by(
    reads: &mut PgConnection,
    (request_id, side): (DealRequestId, Side),
    status: Status,
    offices_told: i64,
) -> sqlx::Result<(Vec<SeenBy>, Vec<DealAgreed>)> {
    let Json(now): Json<DealNoticeWords> = sqlx::query_scalar(&format!(
        "SELECT {FILLED} FROM member.deal_request r JOIN member.deal_notice n ON n.version = r.notice_version \
         WHERE r.request_id = $1"
    ))
    .bind(request_id)
    .fetch_one(&mut *reads)
    .await?;
    let agreed: Vec<AgreedRow> = sqlx::query_as(&format!(
        "SELECT s.recorded_at AS at, s.listing_id, n.version AS notice_version, n.fee_percent::float8 AS fee_percent, \
                s.detail->>'terms_id' AS terms_id, {FILLED} \
         FROM member.deal_request_step s JOIN member.deal_notice n ON n.version = (s.detail->>'notice_version')::integer \
         WHERE s.request_id = $1 ORDER BY s.version DESC"
    ))
    .bind(request_id)
    .fetch_all(reads)
    .await?;
    let agreed = agreed
        .into_iter()
        .map(|row| {
            let Json(DealNoticeWords { buy, sell, one, .. }) = row.words;
            DealAgreed {
                at: row.at,
                listing_id: row.listing_id,
                notice_version: row.notice_version,
                fee_percent: row.fee_percent,
                terms_id: row.terms_id,
                terms: match (row.listing_id, side) {
                    (Some(_), _) => one,
                    (None, Side::Buy) => buy,
                    (None, Side::Sell) => sell,
                },
            }
        })
        .collect();
    Ok((now.seen_by(side, status, offices_told), agreed))
}

#[cfg(test)]
mod tests {
    use anyhow::Context as _;

    use super::{DealNoticeWords, SeenByCode, Side, Status};

    /// The words the store's migration gives the next version.
    fn words() -> anyhow::Result<DealNoticeWords> {
        let sql = include_str!(
            "../../../../migrations/20270101279000_a_fee_notice_keeps_the_words_its_member_read.sql"
        );
        let (_, json) = sql.split_once("DEFAULT '").context("no default")?;
        Ok(serde_json::from_str(
            json.trim_end().trim_end_matches("';"),
        )?)
    }

    #[test]
    fn offices_see_a_request_only_while_it_looks_and_no_one_does_once_it_ended(
    ) -> anyhow::Result<()> {
        let words = words()?;
        let seen = |status, told| {
            let seen = words.clone().seen_by(Side::Buy, status, told);
            seen.into_iter()
                .map(|each| (each.code, each.text))
                .collect::<Vec<_>>()
        };
        let codes = |status, told| {
            seen(status, told)
                .into_iter()
                .map(|(code, _)| code)
                .collect::<Vec<_>>()
        };
        let told = [SeenByCode::Staff, SeenByCode::OfficesTold];
        assert_eq!(codes(Status::Received, 0), told[..1]);
        assert_eq!(codes(Status::Working, 3), told);
        assert_eq!(
            seen(Status::Working, 3)[1].1,
            "조건만 중개사무소 3곳에 보냈어요"
        );
        assert_eq!(codes(Status::Settling, 3), told[..1]);
        assert!(codes(Status::Ended, 3).is_empty());
        Ok(())
    }
}
