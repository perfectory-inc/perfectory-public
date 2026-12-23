//! Transactional Outbox 이벤트의 published language.
//!
//! 모든 이벤트는 `schema_version` 리터럴 필드를
//! 갖는다. Breaking change 시 동일 이름 + 버전 suffix (예: `_v2`) 의 신규 파일을
//! 생성하고 기존 파일은 동결한다. CI 의 `schema-registry-check` job 이 파일 해시 drift 를 차단.
//!
//! 이벤트는 consumer 가 `idempotent` 하게 처리해야 한다 (at-least-once 보장).

pub mod catalog_v1;
