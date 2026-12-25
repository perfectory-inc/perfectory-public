//! Zitadel `JWT` claims — `sub` / `exp` / `iss` / `aud` / `nbf` / 프로젝트 역할.

use serde::{Deserialize, Deserializer, Serialize};
use shared_kernel::member::UserRole;

/// Zitadel `access_token` claims (`OIDC` 표준 + 일부 옵션).
///
/// `aud` 는 단일 문자열 또는 배열 모두 허용 (Zitadel 은 배열로 발급).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Claims {
    /// 사용자 식별자 (Zitadel `sub` claim, `UUID`).
    pub sub: String,
    /// `JWT` ID — `JTI` denylist key. Zitadel 가 항상 발급.
    pub jti: String,
    /// 만료 (`epoch seconds`).
    pub exp: i64,
    /// 미발효 (`epoch seconds`, 옵션).
    #[serde(default)]
    pub nbf: Option<i64>,
    /// 발급자.
    pub iss: String,
    /// 대상 (단일 또는 배열).
    pub aud: Audience,
    /// Zitadel 프로젝트 역할 (`urn:zitadel:iam:org:project:roles` 의 키). 모르는 키는 버려요.
    #[serde(
        default,
        rename = "urn:zitadel:iam:org:project:roles",
        deserialize_with = "role_keys",
        skip_serializing
    )]
    pub roles: Vec<UserRole>,
}

/// `{ 역할키: { 조직id: 도메인 } }` 의 키 중 공짱 역할인 것.
fn role_keys<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<UserRole>, D::Error> {
    let granted: Option<std::collections::BTreeMap<String, serde_json::Value>> =
        Option::deserialize(deserializer)?;
    Ok(granted
        .into_iter()
        .flatten()
        .filter_map(|(key, _)| UserRole::from_key(&key))
        .collect())
}

/// `aud` claim 은 `OIDC` 표준상 단일 문자열 또는 배열 모두 가능해요.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum Audience {
    /// 단일 audience.
    Single(String),
    /// 다수 audience.
    Multiple(Vec<String>),
}

impl Audience {
    /// `expected` 가 audience 목록에 포함되는지 확인.
    #[must_use]
    pub fn contains(&self, expected: &str) -> bool {
        match self {
            Self::Single(s) => s == expected,
            Self::Multiple(v) => v.iter().any(|s| s == expected),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;

    #[test]
    fn audience_single_contains() {
        let a = Audience::Single("client-123".into());
        assert!(a.contains("client-123"));
        assert!(!a.contains("other"));
    }

    #[test]
    fn audience_multiple_contains() {
        let a = Audience::Multiple(vec!["a".into(), "b".into()]);
        assert!(a.contains("a"));
        assert!(a.contains("b"));
        assert!(!a.contains("c"));
    }

    #[test]
    fn audience_empty_multiple_contains_nothing() {
        let a = Audience::Multiple(vec![]);
        assert!(!a.contains("x"));
    }

    #[test]
    fn deserialize_single_aud() {
        let json = r#"{"sub":"u1","jti":"j1","exp":1000,"iss":"http://i","aud":"client-x"}"#;
        let c: Claims = serde_json::from_str(json).expect("parse");
        assert!(matches!(c.aud, Audience::Single(ref s) if s == "client-x"));
        assert_eq!(c.sub, "u1");
        assert_eq!(c.jti, "j1");
        assert_eq!(c.exp, 1000);
        assert_eq!(c.iss, "http://i");
        assert_eq!(c.nbf, None);
    }

    #[test]
    fn deserialize_multiple_aud() {
        let json = r#"{"sub":"u1","jti":"j1","exp":1000,"iss":"http://i","aud":["a","b"]}"#;
        let c: Claims = serde_json::from_str(json).expect("parse");
        assert!(matches!(c.aud, Audience::Multiple(ref v) if v.len() == 2));
    }

    #[test]
    fn deserialize_with_optional_fields() {
        let json = r#"{
            "sub":"u1",
            "jti":"j1",
            "exp":1000,
            "nbf":900,
            "iss":"http://i",
            "aud":"x"
        }"#;
        let c: Claims = serde_json::from_str(json).expect("parse");
        assert_eq!(c.nbf, Some(900));
    }

    #[test]
    fn round_trip_serde() {
        let c = Claims {
            sub: "u1".into(),
            jti: "j1".into(),
            exp: 1000,
            nbf: Some(900),
            iss: "http://i".into(),
            aud: Audience::Multiple(vec!["a".into(), "b".into()]),
            roles: Vec::new(),
        };
        let json = serde_json::to_string(&c).expect("serialize");
        let back: Claims = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(c, back);
    }
}
