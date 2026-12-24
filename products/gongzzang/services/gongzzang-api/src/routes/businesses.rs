//! `/me/businesses` — 사업자 인증(직거래): 회원 서비스가 적은 대표자 이름을 가입 때 본인인증한 이름과 견주고,
//! 사업자번호·개업일·상호·사업장 주소와 함께 국세청 진위확인에 물어 모두 맞고 계속사업자면 신청을 받아요. 주소를 장소로 놓는 몇 분 동안 '확인 중'이고,
//! 그다음 그 사업자의 대표로 올리거나, 중개사무소면 거절하거나(중개사무소 인증으로), 다른 대표가 있으면 직원
//! 확인으로 보내요. 그 사업자로 자기 매물을 직접 낼 수 있어요. 실명은 회원 서비스가 비교에만 쓰고, 여기서도
//! 남기지 않아요.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine as _;
use foundation_platform_client::{
    BusinessAgent, BusinessClaim, BusinessClaimState, BusinessClaimed, BusinessMembership,
    CertificateUploaded, DocumentUploaded,
};
use product_identity_infrastructure::middleware::AuthenticatedUser;
use serde::{Deserialize, Serialize};

// 사무소 소속과 같은 회원 서비스·같은 미들웨어 묶음에 놓여요.
use super::brokerages::BrokeragesState;
use super::members::{client, refused};
use crate::http::problem::{problem, ProblemResponse};

/// `GET /me/businesses` 응답.
#[derive(Debug, Serialize)]
pub struct MyBusinessesResponse {
    /// 내가 대표로 인증된 사업자. 비었으면 직거래 매물을 낼 수 없어요.
    pub businesses: Vec<BusinessMembership>,
    /// 내 최근 사업자 인증 신청과 결과(새것부터). `checking` 이 있으면 웹이 잠시 뒤 다시 읽어요.
    pub claims: Vec<BusinessClaimState>,
}

/// `GET /me/businesses` — 내 사업자.
#[tracing::instrument(skip(state, auth), fields(actor = %auth.member_id))]
pub async fn list_my_businesses(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
) -> Result<Json<MyBusinessesResponse>, ProblemResponse> {
    let members = client(&state.members)?;
    let (businesses, claims) = tokio::try_join!(
        members.businesses(auth.token.as_str()),
        members.business_claims(auth.token.as_str()),
    )
    .map_err(|error| refused(&error))?;
    Ok(Json(MyBusinessesResponse { businesses, claims }))
}

/// `POST /me/businesses` 요청 — 사업자등록증의 사업자번호·개업일·상호·사업장 주소와 본인인증 결과 토큰. 토큰이 개인
/// 값이라 `Debug` 가 없어요.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimBusinessRequest {
    /// 사업자등록번호 10자리.
    pub business_no: String,
    /// 사업자등록증의 개업일(`YYYY-MM-DD`).
    pub start_date: String,
    /// 사업자등록증의 상호, 적힌 그대로.
    pub trade_name: String,
    /// 사업자등록증의 사업장 소재지, 적힌 그대로.
    pub address: String,
    /// 사업자등록증의 주업태(첫 업태) — 국세청이 맞다고 해야 중개사무소 판정에 쓰여요. 없으면 빈 값.
    #[serde(default)]
    pub main_sector: String,
    /// 사업자등록증의 주종목(첫 종목). 없으면 빈 값.
    #[serde(default)]
    pub main_item: String,
    /// 사업자등록증의 대표자 이름 — 대표 본인이면 본인인증한 이름과 같아야 해요.
    pub representative_name: String,
    /// 대표가 아닌 회사 담당자의 신청 — 먼저 올린 위임장·인감증명서. 대표 본인이면 없어요.
    #[serde(default)]
    pub agent: Option<AgentRequest>,
    /// 법인이면 사업자등록증의 법인등록번호 — 국세청이 같이 확인하고, 직거래 매물 등기부의 법인 소유자와 맞춰요.
    #[serde(default)]
    pub corp_no: Option<String>,
    /// 칸을 채운 등록증(`POST /me/business-certificates` 의 답)의 id. 손으로 적었으면 없어요.
    #[serde(default)]
    pub certificate_id: Option<String>,
}

/// 회사 담당자의 신청 쪽 — 국세청이 맞다고 하면 직원이 서류를 확인해요.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRequest {
    /// 올린 위임장의 id.
    pub power_of_attorney: String,
    /// 올린 대표의 인감증명서의 id.
    pub seal_certificate: String,
}

/// `POST /me/businesses` — 사업자 인증 신청. 이미 대표면 그 사업자(200), 국세청이 맞다고 하면 신청(202, 확인 중 또는
/// 직원 확인)으로 답하고, 실패는 웹이 사유를 보여 주도록 문제 종류로 나눠요.
#[tracing::instrument(skip(state, auth, body), fields(actor = %auth.member_id))]
pub async fn claim_business(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Json(body): Json<ClaimBusinessRequest>,
) -> Result<Response, ProblemResponse> {
    let claimed = client(&state.members)?
        .claim_business(
            auth.token.as_str(),
            &BusinessClaim {
                business_no: &body.business_no,
                start_date: &body.start_date,
                trade_name: &body.trade_name,
                address: &body.address,
                representative_name: &body.representative_name,
                main_sector: &body.main_sector,
                main_item: &body.main_item,
                agent: body.agent.as_ref().map(|agent| BusinessAgent {
                    power_of_attorney: &agent.power_of_attorney,
                    seal_certificate: &agent.seal_certificate,
                }),
                corp_no: body
                    .corp_no
                    .as_deref()
                    .filter(|corp_no| !corp_no.trim().is_empty()),
                certificate_id: body.certificate_id.as_deref(),
            },
        )
        .await
        .map_err(|error| refused(&error))?;
    let (type_id, title, status) = match claimed {
        BusinessClaimed::Joined(membership) => return Ok(Json(membership).into_response()),
        BusinessClaimed::Claimed(claim) => {
            return Ok((StatusCode::ACCEPTED, Json(claim)).into_response())
        }
        BusinessClaimed::Refused { outcome, fields } => {
            let (type_id, title) = claim_refusal(&outcome);
            let title = differs(&fields).unwrap_or_else(|| title.to_owned());
            let mut refusal = problem(type_id, &title, StatusCode::UNPROCESSABLE_ENTITY, None);
            refusal.body.fields = fields;
            return Err(refusal);
        }
        BusinessClaimed::NotVerified => (
            "identity-not-verified",
            "본인인증을 마친 회원만 사업자 인증을 할 수 있어요",
            StatusCode::FORBIDDEN,
        ),
        BusinessClaimed::TooManyFailures => (
            "business-claim-too-many",
            "공짱에서 하루에 할 수 있는 신청 횟수를 다 썼어요. 내일 다시 해 주세요",
            StatusCode::TOO_MANY_REQUESTS,
        ),
        BusinessClaimed::Unavailable => (
            "business-registry-unavailable",
            "지금은 국세청 조회를 할 수 없어요. 잠시 후 다시 해 주세요",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        BusinessClaimed::NotAMember => (
            "member-not-found",
            "회원 가입이 필요해요",
            StatusCode::NOT_FOUND,
        ),
    };
    Err(problem(type_id, title, status, None))
}

/// 회원 서비스가 거절한 사유의 문제 종류.
fn claim_refusal(outcome: &str) -> (&'static str, &'static str) {
    match outcome {
        "name_mismatch" => (
            "identity-name-mismatch",
            "적은 이름이 본인인증한 이름과 달라요. 이름을 바꾸셨으면 본인인증을 다시 해 주세요",
        ),
        "no_match" => (
            "business-not-found",
            "국세청 기록과 맞지 않아요. 사업자등록증에 적힌 그대로 적어 주세요",
        ),
        "another_certificate" => (
            "business-certificate-of-another",
            "올린 등록증의 사업자번호가 적은 번호와 달라요. 이 사업자의 등록증을 다시 올리거나 번호를 고쳐 주세요",
        ),
        "suspended" => ("business-suspended", "휴업 중인 사업자는 인증할 수 없어요"),
        "closed" => ("business-closed", "폐업한 사업자는 인증할 수 없어요"),
        "in_office" => (
            "business-in-office",
            "중개사무소에 소속된 회원은 회사(사업자)로 인증할 수 없어요. 사무소에서 먼저 나와 주세요",
        ),
        _ => (
            "business-claim-invalid",
            "사업자번호 10자리·개업일·대표자 이름·상호·사업장 주소를 확인해 주세요",
        ),
    }
}

/// 국세청 기록과 다른 칸을 말하는 글, 다른 칸을 모르면 없어요. 번호·개업일·대표자 이름은 국세청이 셋을 함께만 맞춰 봐서
/// 어느 것인지 알 수 없어요.
fn differs(fields: &[String]) -> Option<String> {
    const AS_WRITTEN: &str = "국세청 기록과 달라요. 사업자등록증에 적힌 그대로 적어 주세요";
    if fields.is_empty() {
        return None;
    }
    if fields.iter().any(|field| field == "business_no") {
        return Some(format!(
            "사업자번호·개업일·대표자 이름 가운데 하나가 {AS_WRITTEN}"
        ));
    }
    let names: Vec<&str> = fields
        .iter()
        .map(|field| match field.as_str() {
            "trade_name" => "상호",
            "address" => "사업장 주소",
            "corp_no" => "법인등록번호",
            _ => "나머지",
        })
        .collect();
    Some(format!("{}가 {AS_WRITTEN}", names.join("·")))
}

/// 등록증 사진의 가장 큰 크기(회원 서비스의 한도, Textract 한 번 읽기의 한도).
pub const CERTIFICATE_MAX_BYTES: usize = 10 * 1024 * 1024;

/// `POST /me/business-certificates` 요청 — 사업자등록증 사진(JPEG·PNG 또는 PDF)과 그 종류. 웹 중계가
/// JSON 만 옮겨서 사진은 base64 로 와요.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UploadCertificateRequest {
    /// `image/jpeg`, `image/png` 또는 `application/pdf`.
    pub media_type: String,
    /// 사진, base64(표준).
    pub photo: String,
}

/// `POST /me/business-certificates` — 등록증 사진을 회원 서비스에 넘겨 한 번 읽어요. 읽은 사업자번호·상호·개업일·
/// 사업장 주소·업태·종목(201)으로 웹이 신청 칸을 채워요. 사진은 회원 서비스가 두고, 여기서는 남기지 않아요.
#[tracing::instrument(skip(state, auth, body), fields(actor = %auth.member_id))]
pub async fn upload_business_certificate(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Json(body): Json<UploadCertificateRequest>,
) -> Result<Response, ProblemResponse> {
    let unreadable = || {
        problem(
            "certificate-unreadable",
            "열 수 없는 파일이에요. 선명한 사진이나 PDF 로 다시 올려 주세요",
            StatusCode::UNPROCESSABLE_ENTITY,
            None,
        )
    };
    let photo = base64::engine::general_purpose::STANDARD
        .decode(body.photo.as_bytes())
        .map_err(|_| unreadable())?;
    if photo.len() > CERTIFICATE_MAX_BYTES {
        return Err(too_large());
    }
    let uploaded = client(&state.members)?
        .upload_business_certificate(auth.token.as_str(), &body.media_type, &photo)
        .await
        .map_err(|error| refused(&error))?;
    let (type_id, title, status) = match uploaded {
        CertificateUploaded::Read(reading) => {
            return Ok((StatusCode::CREATED, Json(reading)).into_response())
        }
        CertificateUploaded::Refused(why) if why == TOO_MANY_PAGES => return Err(too_many_pages()),
        CertificateUploaded::Refused(_) => return Err(unreadable()),
        CertificateUploaded::TooLarge => return Err(too_large()),
        CertificateUploaded::TooMany => (
            "certificate-too-many",
            "오늘은 더 읽을 수 없어요. 직접 적어 신청할 수 있어요",
            StatusCode::TOO_MANY_REQUESTS,
        ),
        CertificateUploaded::Unsupported => (
            "certificate-unsupported-type",
            "JPEG·PNG 사진이나 PDF 만 올릴 수 있어요",
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
        CertificateUploaded::Unavailable => (
            "certificate-reader-unavailable",
            "지금은 등록증을 읽을 수 없어요. 직접 적어 주세요",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        CertificateUploaded::NotAMember => (
            "member-not-found",
            "회원 가입이 필요해요",
            StatusCode::NOT_FOUND,
        ),
    };
    Err(problem(type_id, title, status, None))
}

/// `POST /me/business-documents` 요청 — 회사 담당자의 위임장·인감증명서, 직거래 매물의 등기부 사진과 그 종류. 사진은
/// base64 로 와요.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UploadDocumentRequest {
    /// `power_of_attorney` 위임장, `seal_certificate` 인감증명서 또는 `title_deed` 등기부.
    pub kind: String,
    /// 이 서류를 붙일 자기 매물 — 등기부는 꼭 있어요.
    #[serde(default)]
    pub listing_id: Option<String>,
    /// `image/jpeg`, `image/png` 또는 `application/pdf`.
    pub media_type: String,
    /// 사진, base64(표준).
    pub photo: String,
}

/// `POST /me/business-documents` — 담당자 서류 사진을 회원 서비스에 넘겨요(직원이 봐요). 그 id(201)를 웹이
/// 신청에 넣어요.
#[tracing::instrument(skip(state, auth, body), fields(actor = %auth.member_id))]
pub async fn upload_business_document(
    State(state): State<BrokeragesState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Json(body): Json<UploadDocumentRequest>,
) -> Result<Response, ProblemResponse> {
    let invalid = || {
        problem(
            "document-invalid",
            "열 수 없는 파일이에요. 다시 올려 주세요",
            StatusCode::UNPROCESSABLE_ENTITY,
            None,
        )
    };
    let photo = base64::engine::general_purpose::STANDARD
        .decode(body.photo.as_bytes())
        .map_err(|_| invalid())?;
    if photo.len() > CERTIFICATE_MAX_BYTES {
        return Err(too_large());
    }
    let uploaded = client(&state.members)?
        .upload_business_document(
            auth.token.as_str(),
            (&body.kind, body.listing_id.as_deref()),
            &body.media_type,
            &photo,
        )
        .await
        .map_err(|error| refused(&error))?;
    let (type_id, title, status) = match uploaded {
        DocumentUploaded::Kept(kept) => {
            return Ok((StatusCode::CREATED, Json(kept)).into_response())
        }
        DocumentUploaded::Refused(why) if why == "listing" => (
            "document-listing",
            "등기부는 내 매물에만 올릴 수 있어요",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        DocumentUploaded::Refused(why) if why == TOO_MANY_PAGES => return Err(too_many_pages()),
        DocumentUploaded::Refused(_) => return Err(invalid()),
        DocumentUploaded::TooLarge => return Err(too_large()),
        DocumentUploaded::TooMany => (
            "document-too-many",
            "오늘은 서류를 더 올릴 수 없어요. 내일 다시 해 주세요",
            StatusCode::TOO_MANY_REQUESTS,
        ),
        DocumentUploaded::Unsupported => (
            "certificate-unsupported-type",
            "JPEG·PNG 사진이나 PDF 만 올릴 수 있어요",
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
        DocumentUploaded::NotAMember => (
            "member-not-found",
            "회원 가입이 필요해요",
            StatusCode::NOT_FOUND,
        ),
    };
    Err(problem(type_id, title, status, None))
}

/// 회원 서비스가 쪽이 너무 많은 파일을 거절한 까닭.
const TOO_MANY_PAGES: &str = "too_many_pages";

fn too_many_pages() -> ProblemResponse {
    problem(
        "document-too-many-pages",
        "쪽이 너무 많아요",
        StatusCode::UNPROCESSABLE_ENTITY,
        None,
    )
}

fn too_large() -> ProblemResponse {
    problem(
        "certificate-too-large",
        "10MB 까지 올릴 수 있어요",
        StatusCode::PAYLOAD_TOO_LARGE,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::differs;

    #[test]
    fn a_refusal_names_the_fields_that_differ() {
        let told = |fields: &[&str]| {
            differs(
                &fields
                    .iter()
                    .map(|&field| field.to_owned())
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(told(&[]), None);
        assert_eq!(
            told(&["business_no", "start_date", "representative_name"]).as_deref(),
            Some("사업자번호·개업일·대표자 이름 가운데 하나가 국세청 기록과 달라요. 사업자등록증에 적힌 그대로 적어 주세요")
        );
        assert_eq!(
            told(&["trade_name", "address"]).as_deref(),
            Some("상호·사업장 주소가 국세청 기록과 달라요. 사업자등록증에 적힌 그대로 적어 주세요")
        );
    }
}
