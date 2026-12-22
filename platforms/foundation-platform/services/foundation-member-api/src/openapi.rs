//! The member API's `OpenAPI` document, made from the contract and each module's paths.

use anyhow::bail;
use serde_json::{json, Value};

use crate::{
    answer, body, business, business_document, business_review, certificate, consent, identity,
    inbox, inquiry, office, schema, staff, standing, title_deed, uuid_parameter,
};

/// The member API's `OpenAPI` 3.1 document (`generated/openapi/member.v1.json`): the contract's
/// resources with their `x-` keys and notes left out.
///
/// # Errors
/// The contract is not JSON or has no `$defs`.
// One JSON literal, the document's paths: splitting it would only scatter them.
#[allow(clippy::too_many_lines)]
pub fn openapi_document() -> anyhow::Result<Value> {
    let Some(Value::Object(schemas)) = schema()?.get_mut("$defs").map(Value::take) else {
        bail!("config/member.contract.json has no $defs");
    };
    let mut document = json!({
        "openapi": "3.1.0",
        "info": { "title": "Perfectory member API", "version": "1" },
        "paths": {
            "/v1/members/me": {
                "get": {
                    "operationId": "me",
                    "summary": "로그인한 회원 자신.",
                    "security": [{ "memberToken": [] }],
                    "responses": {
                        "200": answer("로그인 토큰이 가리키는 회원.", "Member"),
                        "401": { "description": "로그인 토큰이 없거나 검증되지 않았다." },
                        "404": { "description": "이 로그인의 회원이 없거나 탈퇴했다." },
                        "503": { "description": "로그인 토큰의 서명 키를 읽지 못했거나, 읽기 감사를 쓰지 못했다(감사 없이는 개인정보를 내보내지 않는다)." }
                    }
                },
                "post": {
                    "operationId": "signUp",
                    "summary": "가입: 로그인 토큰의 사람을 본인인증(필수)으로 회원으로 만든다. 한 사람은 한 회원.",
                    "security": [{ "memberToken": [] }],
                    "requestBody": body("NewMember"),
                    "responses": {
                        "201": answer("새 회원.", "Member"),
                        "401": { "description": "로그인 토큰이 없거나 검증되지 않았다." },
                        "409": { "description": "이 로그인의 회원이 이미 있다. 한 사람은 한 회원: result linked 는 그 본인인증의 회원이 이미 있어 이 로그인 수단을 그 회원에 붙였다(다시 로그인하면 그 회원), result leaving 은 그 회원이 탈퇴해 지우는 중(다음 날 가입)." },
                        "403": answer("가입의 필수 판(x-member.consents.membership) 가운데 동의하지 않은 판이 있다: 본인인증을 쓰기 전에 거절한다.", "ConsentAction"),
                        "422": { "description": "result invalid: 연락처의 전화번호에 숫자가 없다. result identity_refused: 본인인증 기관이 토큰을 받지 않았다(위조·재사용·만료). result consent_not_current: consents 에 가입이 묻는 지금의 판이 아닌 id 가 있다." },
                        "503": { "description": "로그인 토큰의 서명 키를 읽지 못했거나, 감사를 쓰지 못했다(그러면 아무것도 남기지 않는다). 또는 본인인증 기관이나 로그인 디렉터리(Zitadel)에 닿지 못했거나 아직 설정되지 않았다(계약 전 값 없음: 가입도 받지 않는다). result consent_unpublished: 가입의 필수 종류에 지금의 판이 없다(약관이 게시되기 전엔 가입을 받지 않는다)." }
                    }
                },
                "delete": {
                    "operationId": "leave",
                    "summary": "탈퇴: 삭제 원장에 요청을 남기고 탈퇴 판을 쌓는다. 이때부터 회원은 없는 사람이다. 연락처·관심·알림·사무소 소속은 매일 삭제 run 이 지운다.",
                    "security": [{ "memberToken": [] }],
                    "responses": {
                        "202": { "description": "탈퇴를 받았다. 지우기는 다음 삭제 run 에서 끝난다." },
                        "401": { "description": "로그인 토큰이 없거나 검증되지 않았다." },
                        "404": { "description": "이 로그인의 회원이 없거나 탈퇴했다." },
                        "503": { "description": "로그인 토큰의 서명 키를 읽지 못했거나, 삭제 원장에 쓰지 못했다(그러면 탈퇴 판도 쌓지 않는다)." }
                    }
                }
            },
            "/v1/members/me/id": {
                "get": {
                    "operationId": "myMemberId",
                    "summary": "로그인한 회원의 id 와 본인인증을 가졌는지. 개인 값이 없어 감사하지 않는다. 다른 서비스의 쓰기가 작성자를 적는 데, 웹이 본인인증 없는 회원(옛 공짱에서 CI 없이 가져온 회원)에게 본인인증을 받는 데 쓴다.",
                    "security": [{ "memberToken": [] }],
                    "responses": {
                        "200": answer("회원 id.", "MemberRef"),
                        "401": { "description": "로그인 토큰이 없거나 검증되지 않았다." },
                        "404": { "description": "이 로그인의 회원이 없거나 탈퇴했다." },
                        "503": { "description": "로그인 토큰의 서명 키를 읽지 못했다." }
                    }
                }
            },
            "/v1/brokerages/{brokerage_id}": {
                "get": {
                    "operationId": "brokerage",
                    "summary": "중개사무소 하나와 지금 소속된 회원. 상호와 영업 상태는 중개사 명부의 것.",
                    "parameters": [uuid_parameter("brokerage_id")],
                    "responses": {
                        "200": answer("중개사무소.", "Brokerage"),
                        "404": { "description": "그런 중개사무소가 없다." }
                    }
                }
            },
            "/v1/brokerages/{brokerage_id}/members/{member_id}": {
                "get": {
                    "operationId": "brokerageMembership",
                    "summary": "회원이 지금 이 중개사무소에 속해 있나. 매물 쓰기가 중개사의 소속을 묻는 곳.",
                    "parameters": [uuid_parameter("brokerage_id"), uuid_parameter("member_id")],
                    "responses": {
                        "200": answer("지금의 소속.", "BrokerageMembership"),
                        "404": { "description": "지금 속해 있지 않다." }
                    }
                }
            }
        },
        "components": {
            "schemas": schemas,
            "securitySchemes": {
                "memberToken": { "type": "http", "scheme": "bearer", "bearerFormat": "JWT", "description": "회원의 로그인 토큰 (Zitadel)." },
                "productCaller": { "type": "http", "scheme": "bearer", "description": "공짱 API 만 가진 비밀(회원 로그인 경로): 회원 API 와 둘이 나눠 가진다." },
                "staffToken": { "type": "http", "scheme": "bearer", "bearerFormat": "JWT", "description": "직원의 토큰 (Zitadel 직원 프로젝트, 더니어가 옮긴다). 경로마다 역할: 약관은 x-member.terms_staff, 사무소 소속은 x-member.office_staff, 문의함은 x-member.inquiry_staff." }
            }
        }
    });
    if let Some(Value::Object(paths)) = document.get_mut("paths") {
        paths.extend(inbox::openapi_paths());
        paths.extend(consent::openapi_paths());
        paths.extend(office::openapi_paths());
        paths.extend(staff::openapi_paths());
        paths.extend(inquiry::openapi_paths());
        paths.extend(business::openapi_paths());
        paths.extend(business_review::openapi_paths());
        paths.extend(standing::openapi_paths());
        paths.extend(certificate::openapi_paths());
        paths.extend(business_document::openapi_paths());
        paths.extend(title_deed::openapi_paths());
        paths.extend(identity::openapi_paths());
        paths.extend(crate::sign_in::openapi_paths());
    }
    publish(&mut document);
    Ok(document)
}

/// Leaves out the contract's `x-` keys and notes and points its `$defs` references at the components.
fn publish(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| !key.starts_with("x-") && key != "$comment");
            if let Some(Value::String(reference)) = map.get_mut("$ref") {
                *reference = reference.replace("#/$defs/", "#/components/schemas/");
            }
            map.values_mut().for_each(publish);
        }
        Value::Array(items) => items.iter_mut().for_each(publish),
        _ => {}
    }
}
