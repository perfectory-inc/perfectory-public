//! 회원 — 플랫폼 회원 서비스(member API)의 회원 id 와 로그인 토큰이 주는 역할.
//!
//! 공짱은 회원을 따로 두지 않아요: 사람은 회원 서비스의 `member_id` 로만 가리키고,
//! 역할은 Zitadel 이 토큰에 싣는 프로젝트 역할이에요.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 회원 서비스의 회원 id (UUID v7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MemberId(Uuid);

impl MemberId {
    /// `id` 의 회원.
    #[must_use]
    pub const fn new(id: Uuid) -> Self {
        Self(id)
    }

    /// 숫자 `n` 으로 만든 합성 id (시험·개발용).
    #[must_use]
    pub const fn from_u128(n: u128) -> Self {
        Self(Uuid::from_u128(n))
    }

    /// 저장하고 보내는 값.
    #[must_use]
    pub const fn as_uuid(&self) -> Uuid {
        self.0
    }
}

impl fmt::Display for MemberId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for MemberId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

/// 로그인 토큰의 역할 (Zitadel 프로젝트 역할 키).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UserRole {
    /// 매수자.
    Buyer,
    /// 매도자.
    Seller,
    /// 시행사.
    Developer,
    /// 기업 사용자.
    Enterprise,
    /// 운영자.
    Operator,
    /// 관리자.
    Admin,
}

impl UserRole {
    /// 모든 역할.
    pub const ALL: [Self; 6] = [
        Self::Buyer,
        Self::Seller,
        Self::Developer,
        Self::Enterprise,
        Self::Operator,
        Self::Admin,
    ];

    /// Zitadel 역할 키이자 화면이 쓰는 이름.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Buyer => "Buyer",
            Self::Seller => "Seller",
            Self::Developer => "Developer",
            Self::Enterprise => "Enterprise",
            Self::Operator => "Operator",
            Self::Admin => "Admin",
        }
    }

    /// 역할 키 `key` 의 역할. 모르는 키는 `None` (다른 제품의 역할).
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.as_str() == key)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::{MemberId, UserRole};

    #[test]
    fn a_member_id_is_its_uuid() {
        let raw = "0193b8e0-0000-7000-8000-000000000001";
        let id: MemberId = raw.parse().expect("uuid");
        assert_eq!(id.to_string(), raw);
        assert_eq!(
            serde_json::to_string(&id).expect("json"),
            format!("\"{raw}\"")
        );
        assert!("usr_01HXY3NK0Z9F6S1B2C3D4E5F6G"
            .parse::<MemberId>()
            .is_err());
    }

    #[test]
    fn a_role_is_read_from_its_key() {
        assert_eq!(UserRole::from_key("Operator"), Some(UserRole::Operator));
        assert_eq!(UserRole::from_key("operator"), None);
        // A broker is a member holding an office in the member service, not a token role.
        assert_eq!(UserRole::from_key("Broker"), None);
        assert!(UserRole::ALL
            .iter()
            .all(|role| UserRole::from_key(role.as_str()) == Some(*role)));
    }
}
