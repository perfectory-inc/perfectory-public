//! The listing writes' `OpenAPI` operations: the body schema, create and edit, one `{listing_id}:{action}` per
//! transition a request makes, the members' reads and the review reads.

use serde_json::{json, Value};

use crate::write::{Lifecycle, SERVER_FIELDS};

/// A write's body: the listing's schema without the fields the service sets.
#[must_use]
pub fn fields_schema(listing: &serde_json::Map<String, Value>) -> Value {
    let mut fields = listing.clone();
    if let Some(Value::Object(properties)) = fields.get_mut("properties") {
        for field in SERVER_FIELDS {
            properties.remove(field);
        }
    }
    if let Some(Value::Array(required)) = fields.get_mut("required") {
        required.retain(|name| {
            !name
                .as_str()
                .is_some_and(|name| SERVER_FIELDS.contains(&name))
        });
    }
    fields.insert(
        "description".to_owned(),
        json!("쓰기의 본문: 매물의 필드. listing_id·version·status·published_at·updated_at·place_id·real_ownership_verified 는 서비스가 정하고(회원이 자기 실소유를 적지 않는다), transaction_method 는 내는 쪽을 따른다(사무소면 brokerage, 사업자면 direct)."),
    );
    Value::Object(fields)
}

/// The write operations of `document`: create and edit, and one `{listing_id}:{action}` per other transition.
pub fn operations(document: &mut Value, lifecycle: &Lifecycle) {
    let version = json!({ "name": "If-Match", "in": "header", "required": true, "description": "바꾸는 판의 ETag (\"<판>\").", "schema": { "type": "string" } });
    let id = json!({ "name": "listing_id", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } });
    let listing =
        json!({ "application/json": { "schema": { "$ref": "#/components/schemas/Listing" } } });
    let refused = |extra: Value| {
        let mut answers = json!({
            "401": { "description": "로그인 토큰이 없거나 맞지 않다." },
            "422": { "description": "본문이 계약에 맞지 않다." },
            "503": { "description": "토큰 발급자·회원 서비스·저장소가 답하지 않았다." }
        });
        if let (Value::Object(answers), Value::Object(extra)) = (&mut answers, extra) {
            answers.extend(extra);
        }
        answers
    };
    let paths = &mut document["paths"];
    paths["/v1/listings"]["post"] = json!({
        "operationId": "createListing",
        "summary": "새 매물: 첫 판은 초안, 부른 회원이 소유자(중개보조원이 내면 사무소 대표). 사무소(brokerage_id) 하나나 사업자(business_id, 직거래) 하나가 낸다.",
        "security": [{ "member": [] }],
        "parameters": [
            { "name": "brokerage_id", "in": "query", "description": "매물을 내는 사무소. 부른 회원이 그 소속이어야 한다.", "schema": { "type": "string", "format": "uuid" } },
            { "name": "business_id", "in": "query", "description": "자기 매물을 직접 내는 사업자. 부른 회원이 국세청으로 확인된 그 대표여야 한다.", "schema": { "type": "string", "format": "uuid" } }
        ],
        "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/ListingFields" } } } },
        "responses": refused(json!({
            "201": { "description": "첫 판. ETag 가 그 판이다.", "content": listing },
            "403": { "description": "회원이 아니거나 그 사무소의 소속·그 사업자의 대표가 아니다." },
            "422": { "description": "본문이 계약에 맞지 않거나, 사무소와 사업자 중 하나만 이름 대지 않았다." }
        }))
    });
    let transition = |summary: &str, body: Value| {
        let mut operation = json!({
            "summary": summary,
            "security": [{ "member": [] }],
            "parameters": [id, version],
            "responses": refused(json!({
                "200": { "description": "새 판. ETag 가 그 판이다.", "content": listing },
                "403": { "description": "부른 이가 이 전이를 할 수 없다." },
                "404": { "description": "그런 매물이 없거나 부른 이의 매물이 아니다." },
                "409": { "description": "지금 상태에서는 이 전이가 없다." },
                "412": { "description": "If-Match 의 판이 가장 새 판이 아니다." },
                "428": { "description": "If-Match 가 없다." }
            }))
        });
        if !body.is_null() {
            operation["requestBody"] = body;
        }
        operation
    };
    let mut edit = transition(
        "매물을 고친 새 초안.",
        json!({ "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/ListingFields" } } } }),
    );
    edit["operationId"] = json!("editListing");
    paths["/v1/listings/{listing_id}"]["put"] = edit;
    let mut actions: Vec<&str> = lifecycle
        .transitions
        .iter()
        .filter(|t| t.from.is_some() && t.action != "edit" && t.routed())
        .map(|t| t.action.as_str())
        .collect();
    actions.dedup();
    for action in actions {
        let to = lifecycle
            .transitions
            .iter()
            .find(|t| t.action == action)
            .map_or("", |t| t.to.as_str());
        let reason = json!({ "required": action == "reject", "content": { "application/json": { "schema": {
            "type": "object", "additionalProperties": false,
            "properties": { "reason": { "type": "string", "maxLength": crate::write::NOTE_MAX_CHARS, "description": "사유 (감사 기록에 남는다)." } },
            "required": if action == "reject" { json!(["reason"]) } else { json!([]) }
        } } } });
        let mut operation = transition(&format!("{action}: 상태 {to} 인 새 판."), reason);
        operation["operationId"] = json!(format!("{action}Listing"));
        paths[format!("/v1/listings/{{listing_id}}:{action}")]["post"] = operation;
    }
    member_reads(paths, &refused, &id);
    review_operations(paths);
    crate::report::operations(paths, &lifecycle.report);
}

/// The reads of a member's own listings, for `operations`.
fn member_reads(paths: &mut Value, refused: &impl Fn(Value) -> Value, id: &Value) {
    let reason = json!({ "type": ["string", "null"], "description": "가장 최근 반려 뒤 아직 다시 검토를 요청하지 않았으면(반려된 판이나 그것을 고친 초안) 검토자가 적은 사유, 아니면 null." });
    paths["/v1/listings/{listing_id}/newest"]["get"] = json!({
        "operationId": "newestListing",
        "summary": "매물 하나의 가장 새 판(상태와 상관없이)과 그 사진마다 짧은 수명의 서명된 GET: 소유자·사무소 소속·검토자만. 고치기는 listing.version 을 If-Match 에 \"<판>\" 으로 적는다.",
        "security": [{ "member": [] }],
        "parameters": [id],
        "responses": refused(json!({
            "200": { "description": "가장 새 판과 사진 주소.", "content": { "application/json": { "schema": {
                "type": "object", "required": ["listing", "photos", "expires_at", "rejection_reason"], "additionalProperties": false,
                "properties": {
                    "listing": { "$ref": "#/components/schemas/Listing" },
                    "photos": { "type": "array", "description": "listing.photos 의 순서대로.", "items": {
                        "type": "object", "required": ["key", "url"], "additionalProperties": false,
                        "properties": { "key": { "type": "string" }, "url": { "type": "string", "format": "uri", "description": "서명된 GET." } }
                    } },
                    "expires_at": { "type": ["string", "null"], "format": "date-time", "description": "url 들이 끝나는 때. 사진이 없으면 null." },
                    "rejection_reason": reason
                }
            } } } },
            "404": { "description": "그런 매물이 없거나, 부른 이가 그 매물의 소유자·사무소 소속·검토자가 아니다." }
        }))
    });
    paths["/v1/listings/{listing_id}/photos"]["get"] = json!({
        "operationId": "shownListingPhotos",
        "summary": "게시된 매물 중 부른 이는 보지만 엣지가 내지 않는 것(visibility 가 public 이 아닌 것)의 사진마다 짧은 수명의 서명된 GET. public 매물의 사진은 엣지에 있다.",
        "security": [{ "member": [] }],
        "parameters": [id],
        "responses": refused(json!({
            "200": { "description": "사진 주소.", "content": { "application/json": { "schema": {
                "type": "object", "required": ["photos", "expires_at"], "additionalProperties": false,
                "properties": {
                    "photos": { "type": "array", "description": "매물 photos 의 순서대로.", "items": {
                        "type": "object", "required": ["key", "url"], "additionalProperties": false,
                        "properties": { "key": { "type": "string" }, "url": { "type": "string", "format": "uri", "description": "서명된 GET." } }
                    } },
                    "expires_at": { "type": ["string", "null"], "format": "date-time", "description": "url 들이 끝나는 때. 사진이 없으면 null." }
                }
            } } } },
            "404": { "description": "그런 매물이 없거나, 게시되지 않았거나, 부른 이가 볼 수 없거나, public 이다." }
        }))
    });
    paths["/v1/listings/mine"]["get"] = json!({
        "operationId": "myListings",
        "summary": "부른 회원의 매물마다 가장 새 판(상태와 상관없이), 가장 최근에 쓴 것부터 쪽으로, 아직 다시 검토를 요청하지 않은 반려면 그 사유와 함께. scope=office 면 부른 회원이 소속된 사무소들과 대표인 사업자들의 매물.",
        "security": [{ "member": [] }],
        "parameters": [
            { "name": "scope", "in": "query", "description": "own(기본): 소유한 매물 중 사무소·사업자가 없거나 아직 그 소속·대표인 것(매물은 그 사무소·사업자의 것이라 나간 사람의 목록엔 없음). office: 소속 사무소들과 대표인 사업자들이 낸 매물(그 소속·대표는 매물의 당사자).", "schema": { "type": "string", "enum": ["own", "office"] } },
            { "name": "limit", "in": "query", "description": "한 쪽의 매물 수, 1~200(기본 50).", "schema": { "type": "integer", "minimum": 1, "maximum": 200 } },
            { "name": "cursor", "in": "query", "description": "앞 쪽이 준 next_cursor.", "schema": { "type": "string" } }
        ],
        "responses": refused(json!({
            "200": { "description": "내 매물.", "content": { "application/json": { "schema": {
                "type": "object", "required": ["listings", "next_cursor"], "additionalProperties": false,
                "properties": {
                    "listings": { "type": "array", "items": {
                        "type": "object", "required": ["listing", "rejection_reason"], "additionalProperties": false,
                        "properties": {
                            "listing": { "$ref": "#/components/schemas/Listing" },
                            "rejection_reason": reason
                        }
                    } },
                    "next_cursor": { "type": ["string", "null"], "description": "다음 쪽의 cursor. 마지막 쪽이면 null." }
                }
            } } } },
            "400": { "description": "scope·limit·cursor 가 맞지 않다." },
            "403": { "description": "회원 토큰이 아니다(검토자의 직원 토큰)." }
        }))
    });
}

/// The reviewer's reads, for `operations`.
fn review_operations(paths: &mut Value) {
    let id = json!({ "name": "listing_id", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } });
    let review = |extra: Value| {
        let mut answers = json!({
            "401": { "description": "로그인 토큰이 없거나 맞지 않다." },
            "403": { "description": "검토자(역할 claim 의 Operator·Admin)가 아니다." },
            "503": { "description": "토큰 발급자·저장소가 답하지 않았다." }
        });
        if let (Value::Object(answers), Value::Object(extra)) = (&mut answers, extra) {
            answers.extend(extra);
        }
        answers
    };
    paths["/v1/review/listings"]["get"] = json!({
        "operationId": "reviewListings",
        "summary": "검토를 기다리는 매물: 매물마다 가장 새 판(검토 중), 오래 기다린 것부터. 게시·반려는 문서의 version 을 If-Match 에 \"<판>\" 으로 적는다.",
        "security": [{ "member": [] }],
        "parameters": [
            { "name": "limit", "in": "query", "description": "한 쪽의 매물 수 (1~200, 기본 50).", "schema": { "type": "integer", "minimum": 1, "maximum": 200 } },
            { "name": "cursor", "in": "query", "description": "앞 쪽이 준 next_cursor.", "schema": { "type": "string" } }
        ],
        "responses": review(json!({
            "200": { "description": "한 쪽.", "content": { "application/json": { "schema": {
                "type": "object", "required": ["listings", "next_cursor"], "additionalProperties": false,
                "properties": {
                    "listings": { "type": "array", "items": { "$ref": "#/components/schemas/Listing" } },
                    "next_cursor": { "type": ["string", "null"], "description": "다음 쪽의 cursor. 마지막 쪽이면 null." }
                }
            } } } },
            "400": { "description": "limit 이나 cursor 가 맞지 않다." }
        }))
    });
    paths["/v1/review/listings/{listing_id}"]["get"] = json!({
        "operationId": "reviewListing",
        "summary": "매물 하나의 가장 새 판(상태와 상관없이), 그 필지의 위치, 그것을 낸 사업자: 직거래 승인 때 등기부의 소유자(법인등록번호)를 그 사업자와 맞춰 본다. 사업자는 공개 읽기에는 없다.",
        "security": [{ "member": [] }],
        "parameters": [id],
        "responses": review(json!({
            "200": { "description": "가장 새 판과 그 사업자(직거래가 아니면 null).", "content": { "application/json": { "schema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["listing", "business_id", "location"],
                "properties": {
                    "listing": { "$ref": "#/components/schemas/Listing" },
                    "business_id": { "type": ["string", "null"], "format": "uuid" },
                    "location": {
                        "description": "대표 필지의 위치. 필지를 적지 않은 매물이면 null.",
                        "oneOf": [{ "type": "null" }, {
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["status", "point"],
                            "properties": {
                                "status": {
                                    "type": "string", "enum": ["found", "looking", "no_parcel", "no_marker"],
                                    "description": "found 찾음, looking 찾는 중(접수 뒤 약 3분), no_parcel 그 PNU 의 필지가 없음, no_marker 필지는 있으나 점이 없음."
                                },
                                "point": {
                                    "type": ["array", "null"], "items": { "type": "number" }, "minItems": 2, "maxItems": 2,
                                    "description": "[경도, 위도] (EPSG:4326)."
                                }
                            }
                        }]
                    }
                }
            } } } },
            "404": { "description": "그런 매물이 없다." }
        }))
    });
}
